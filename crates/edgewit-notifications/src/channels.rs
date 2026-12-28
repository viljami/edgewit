//! Every configuration, by its id: what the API's requests do to them.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

use crate::{
    Refusal,
    config::{Body, Config},
};

pub mod list;

/// The configurations, as they are stored too.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Channels(BTreeMap<String, Entry>);

/// One of them, and when it was made and last changed, in milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(rename = "created_time_ms")]
    pub created: i64,
    #[serde(rename = "last_updated_time_ms")]
    pub updated: i64,
    pub config: Config,
    /// The backend roles of who made it. Without any it is everybody's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub access: Vec<String>,
}

impl Serialize for Config {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.render().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Config {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let config = Value::deserialize(deserializer)?;
        Self::parse(&config).map_err(|refusal| serde::de::Error::custom(refusal.reason))
    }
}

/// The `config` of a request's body.
///
/// # Errors
///
/// It has none, or one that [`Config::parse`] refuses.
pub fn requested(body: &Value) -> Result<Config, Refusal> {
    let config = body.get("config");
    Config::parse(config.ok_or_else(|| Refusal::bad("config field absent"))?)
}

/// The id a request's body gives a new configuration, if it does.
///
/// # Errors
///
/// An id with other characters than letters, digits, `_` and `-`, or without any.
pub fn requested_id(body: &Value) -> Result<Option<&str>, Refusal> {
    let Some(id) = body.get("config_id").and_then(Value::as_str) else {
        return Ok(None);
    };
    let fits = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    if !id.is_empty() && id.chars().all(|c| fits(&c)) {
        return Ok(Some(id));
    }
    let wrong: String = id.chars().filter(|c| !fits(c)).collect();
    Err(Refusal::bad(format!("Invalid characters in id : {wrong}")))
}

fn missing(id: &str) -> Refusal {
    Refusal::status(404, format!("NotificationConfig {id} not found"))
}

impl Channels {
    /// How many bytes they have as JSON.
    #[must_use]
    pub fn size(&self) -> usize {
        serde_json::to_vec(self).map_or(0, |bytes| bytes.len())
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.0.get(id)
    }

    /// Keeps only what `may_stay`.
    pub fn retain(&mut self, may_stay: impl Fn(&Entry) -> bool) {
        self.0.retain(|_, entry| may_stay(entry));
    }

    /// Adds `config` as `id`, for the backend roles `access`.
    ///
    /// # Errors
    ///
    /// 409 when the id is taken, and those of a mail channel whose server or groups are not there.
    pub fn create(
        &mut self,
        id: &str,
        config: Config,
        access: Vec<String>,
        now: i64,
    ) -> Result<(), Refusal> {
        if self.0.contains_key(id) {
            let reason = format!(
                "Document version conflict putting {id} in index .opensearch-notifications-config"
            );
            return Err(Refusal::status(409, reason));
        }
        self.check(&config)?;
        let entry = Entry {
            created: now,
            updated: now,
            config,
            access,
        };
        self.0.insert(id.to_owned(), entry);
        Ok(())
    }

    /// Replaces `id` with `config`.
    ///
    /// # Errors
    ///
    /// 404 without it, 409 for another type, and those of a mail channel whose server or groups are not there.
    pub fn update(&mut self, id: &str, config: Config, now: i64) -> Result<(), Refusal> {
        self.check(&config)?;
        let entry = self.0.get_mut(id).ok_or_else(|| missing(id))?;
        if entry.config.body.kind() != config.body.kind() {
            let reason = "Config type cannot be changed after creation";
            return Err(Refusal::status(409, reason));
        }
        entry.updated = now;
        entry.config = config;
        Ok(())
    }

    /// Removes `ids`, all or none.
    ///
    /// # Errors
    ///
    /// 404 when one is not there.
    pub fn delete(&mut self, ids: &[&str]) -> Result<Value, Refusal> {
        self.all(ids)?;
        for id in ids {
            self.0.remove(*id);
        }
        let deleted: BTreeMap<_, _> = ids.iter().map(|id| (*id, "OK")).collect();
        Ok(json!({"delete_response_list": deleted}))
    }

    /// Checks that `ids` are there.
    fn all(&self, ids: &[&str]) -> Result<(), Refusal> {
        let gone = |id: &&&str| !self.0.contains_key(**id);
        let gone: Vec<&str> = ids.iter().filter(gone).copied().collect();
        match (gone.as_slice(), ids) {
            ([], _) => Ok(()),
            ([id], [_]) => Err(missing(id)),
            (gone, _) => Err(missing(&format!("[{}]", gone.join(", ")))),
        }
    }

    /// Checks that a mail channel names a mail server and groups.
    fn check(&self, config: &Config) -> Result<(), Refusal> {
        let Body::Email(email) = &config.body else {
            return Ok(());
        };
        let named: Vec<&String> = std::iter::once(&email.account)
            .chain(&email.groups)
            .collect();
        let gone: Vec<&str> = named
            .iter()
            .filter(|id| !self.0.contains_key(**id))
            .map(|id| id.as_str())
            .collect();
        if !gone.is_empty() {
            let reason = format!("Config IDs not found:[{}]", gone.join(", "));
            return Err(Refusal::status(404, reason));
        }
        for (at, id) in named.into_iter().enumerate() {
            let fits = match self.0.get(id).map(|entry| &entry.config.body) {
                Some(Body::Smtp(_)) => at == 0,
                Some(Body::Group(_)) => at > 0,
                _ => false,
            };
            if !fits {
                let reason =
                    format!("configId {id} is not a valid email group ID or email account ID");
                return Err(Refusal::status(406, reason));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
