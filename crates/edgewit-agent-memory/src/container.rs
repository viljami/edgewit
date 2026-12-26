//! A container as it is made, changed and shown.

use edgewit_ml::{
    Refusal,
    fields::{Fields, object, text},
    id,
};
use serde_json::{Map, Value, json};

use crate::{CREATED, UPDATED, access::User, config::Config, read::words};

/// The most characters that a backend role has.
const ROLE: usize = 128;

/// A container that is to be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct New {
    /// Its id, if the caller chose one.
    pub id: Option<String>,
    pub config: Config,
    name: String,
    description: Option<String>,
    roles: Option<Vec<String>>,
}

impl New {
    /// The container that `body` describes. `random` makes the ends of ids.
    ///
    /// # Errors
    ///
    /// Something in it cannot be used.
    pub fn read(body: &Value, random: &dyn Fn() -> String) -> Result<Self, Refusal> {
        let fields = object(body, "memory container")?;
        let id = text(fields, "memory_container_id")?;
        let mut config = Config::read(fields.get("configuration"), random)?;
        let new = Self {
            name: text(fields, "name")?.ok_or_else(|| Refusal::bad("name is null"))?,
            description: text(fields, "description")?,
            roles: roles(fields)?,
            config: config.clone(),
            id,
        };
        if let Some(id) = &new.id {
            id::check("memory container", id)?;
        }
        config.check()?;
        config.complete(random);
        Ok(Self { config, ..new })
    }

    /// The document that keeps it, for `owner`.
    #[must_use]
    pub fn document(&self, owner: Option<&User>, now: i64) -> Value {
        let mut document = json!({
            "name": self.name, "configuration": self.config.show(), CREATED: now, UPDATED: now,
        });
        if let Some(description) = &self.description {
            document["description"] = json!(description);
        }
        if let Some(roles) = self.roles.as_ref().filter(|roles| !roles.is_empty()) {
            document["backend_roles"] = json!(roles);
        }
        if let Some(owner) = owner {
            document["owner"] = owner.show();
        }
        document
    }
}

fn roles(fields: &Fields) -> Result<Option<Vec<String>>, Refusal> {
    let roles = words(fields, "backend_roles")?;
    for role in roles.iter().flatten() {
        let is_usable = |c: char| c.is_alphanumeric() || ":+=,.@-_/".contains(c);
        let reason = if role.trim().is_empty() {
            "Backend role cannot be empty or blank".to_owned()
        } else if role.chars().count() > ROLE {
            format!("Backend role exceeds maximum length of {ROLE} characters: {role}")
        } else if !role.chars().all(is_usable) {
            format!(
                "Backend role contains invalid characters. Only alphanumeric characters and :+=,.@-_/ are allowed: {role}"
            )
        } else {
            continue;
        };
        return Err(Refusal::parse(reason));
    }
    Ok(roles)
}

/// The configuration of the container `document`.
///
/// # Errors
///
/// It is damaged.
pub fn config(document: &Value) -> Result<Config, Refusal> {
    Config::read(document.get("configuration"), &String::new)
}

/// The fields of the container `document` that `body` changes, with the configuration that it has then, if that changes.
/// `random` makes the ends of ids.
///
/// # Errors
///
/// Something in it cannot be used, or not with what is there.
pub fn change(
    document: &Value,
    body: &Value,
    now: i64,
    random: &dyn Fn() -> String,
) -> Result<(Map<String, Value>, Option<Config>), Refusal> {
    let fields = object(body, "memory container")?;
    let mut changed = Map::from_iter([(UPDATED.to_owned(), now.into())]);
    for name in ["name", "description"] {
        if let Some(text) = text(fields, name)? {
            changed.insert(name.to_owned(), text.into());
        }
    }
    if let Some(roles) = roles(fields)? {
        changed.insert("backend_roles".to_owned(), roles.into());
    }
    let new = fields.get("configuration").filter(|new| !new.is_null());
    let Some(new) = new else {
        return Ok((changed, None));
    };
    let mut config = config(document)?;
    config.update(new, random)?;
    changed.insert("configuration".to_owned(), config.show());
    Ok((changed, Some(config)))
}

/// The container `document` as OpenSearch shows it.
#[must_use]
pub fn show(document: &Value) -> Value {
    let names = [
        "name",
        "description",
        "owner",
        CREATED,
        UPDATED,
        "configuration",
        "backend_roles",
    ];
    crate::change::picked(document, &names)
}

#[cfg(test)]
mod tests;
