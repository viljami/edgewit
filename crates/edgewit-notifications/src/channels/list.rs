//! `GET …/configs` and `GET …/channels`: which configurations a request asks for, in which order.

use std::cmp::Ordering;

use serde_json::{Value, json};

use super::{Channels, Entry, missing};
use crate::Refusal;

/// The parameters that look for words in a field, each named like it.
const FIELDS: &[&str] = &[
    "name",
    "description",
    "slack.url",
    "chime.url",
    "microsoft_teams.url",
    "webhook.url",
    "smtp_account.host",
    "smtp_account.from_address",
    "smtp_account.method",
    "email.email_account_id",
    "email.email_group_id_list",
    "email.recipient_list.recipient",
    "email_group.recipient_list.recipient",
];

/// Every parameter a list takes.
pub const PARAMS: &[&str] = &[
    "config_id",
    "config_id_list",
    "from_index",
    "max_items",
    "sort_field",
    "sort_order",
    "config_type",
    "is_enabled",
    "created_time_ms",
    "last_updated_time_ms",
    "query",
    "text_query",
    "name",
    "description",
    "slack.url",
    "chime.url",
    "microsoft_teams.url",
    "webhook.url",
    "smtp_account.host",
    "smtp_account.from_address",
    "smtp_account.method",
    "email.email_account_id",
    "email.email_group_id_list",
    "email.recipient_list.recipient",
    "email_group.recipient_list.recipient",
];

/// What to sort by.
const SORTS: &[&str] = &[
    "last_updated_time_ms",
    "created_time_ms",
    "is_enabled",
    "config_type",
    "name",
    "description",
];

/// How many a list shows when it is not told.
const MOST: usize = 100;

type Params<'a> = &'a [(String, String)];

impl Channels {
    /// The ids that `params` name.
    #[must_use]
    pub fn named(params: Params<'_>) -> Vec<&str> {
        params
            .iter()
            .filter(|(name, _)| matches!(name.as_str(), "config_id" | "config_id_list"))
            .flat_map(|(_, ids)| ids.split(','))
            .filter(|id| !id.is_empty())
            .collect()
    }

    /// Every configuration that `params` ask for.
    ///
    /// # Errors
    ///
    /// 404 when an id it names is not there, and a parameter that cannot be used.
    pub fn list(&self, params: Params) -> Result<Value, Refusal> {
        let ids = Self::named(params);
        self.all(&ids)?;
        let mut found = Vec::new();
        for (id, entry) in &self.0 {
            if (ids.is_empty() || ids.contains(&id.as_str())) && fits(entry, params)? {
                found.push((id, entry));
            }
        }
        sort(&mut found, params)?;
        let total = found.len();
        let from = number(params, "from_index")?.unwrap_or(0);
        let most = match number(params, "max_items")? {
            Some(0) => return Err(not_positive()),
            most => most.unwrap_or(MOST),
        };
        let shown: Vec<Value> = found
            .into_iter()
            .skip(from)
            .take(most)
            .map(|(id, entry)| {
                json!({
                    "config_id": id,
                    "last_updated_time_ms": entry.updated,
                    "created_time_ms": entry.created,
                    "config": entry.config.render(),
                })
            })
            .collect();
        Ok(json!({
            "start_index": from,
            "total_hits": total,
            "total_hit_relation": "eq",
            "config_list": shown,
        }))
    }

    /// The configuration `id`, as a list of one.
    ///
    /// # Errors
    ///
    /// 404 without it.
    pub fn show(&self, id: &str) -> Result<Value, Refusal> {
        if !self.0.contains_key(id) {
            return Err(missing(id));
        }
        self.list(&[("config_id".to_owned(), id.to_owned())])
    }

    /// The channels, without their secrets, as those who may only use them see them.
    #[must_use]
    pub fn features(&self) -> Value {
        let mut channels: Vec<(&String, &Entry)> = self
            .0
            .iter()
            .filter(|(_, entry)| entry.config.body.is_channel())
            .collect();
        channels.sort_by_key(|(_, entry)| entry.updated);
        let shown: Vec<Value> = channels
            .iter()
            .map(|(id, entry)| {
                json!({
                    "config_id": id,
                    "name": entry.config.name,
                    "description": entry.config.description,
                    "config_type": entry.config.body.kind(),
                    "is_enabled": entry.config.enabled,
                })
            })
            .collect();
        json!({
            "start_index": 0,
            "total_hits": shown.len(),
            "total_hit_relation": "eq",
            "channel_list": shown,
        })
    }
}

fn not_positive() -> Refusal {
    Refusal {
        kind: "action_request_validation_exception",
        ..Refusal::bad("Validation Failed: 1: maxItems is not +ve;")
    }
}

fn last<'a>(params: Params<'a>, name: &str) -> Option<&'a str> {
    let mut named = params.iter().rev().filter(|(key, _)| key == name);
    named.next().map(|(_, value)| value.as_str())
}

fn number(params: Params, name: &str) -> Result<Option<usize>, Refusal> {
    let Some(text) = last(params, name) else {
        return Ok(None);
    };
    match text.parse::<i64>().map(usize::try_from) {
        Ok(Ok(number)) => Ok(Some(number)),
        Ok(Err(_)) => Err(not_positive()),
        Err(_) => Err(Refusal::bad(format!(
            "[{name}] must be a number, got [{text}]"
        ))),
    }
}

/// Whether `entry` is what every filter of `params` asks for.
fn fits(entry: &Entry, params: Params) -> Result<bool, Refusal> {
    let shown = entry.config.render();
    for (name, asked) in params {
        let fits = match name.as_str() {
            "config_type" => asked
                .split(',')
                .any(|kind| kind == entry.config.body.kind()),
            "is_enabled" => *asked == entry.config.enabled.to_string(),
            "created_time_ms" => within(entry.created, asked)?,
            "last_updated_time_ms" => within(entry.updated, asked)?,
            "query" | "text_query" => FIELDS.iter().any(|field| holds(&shown, field, asked)),
            field if FIELDS.contains(&field) => holds(&shown, field, asked),
            _ => true,
        };
        if !fits {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `time` is `asked`: a time, or the first and the last of a span, `<from>..<to>`.
fn within(time: i64, asked: &str) -> Result<bool, Refusal> {
    let (from, to) = asked.split_once("..").unwrap_or((asked, asked));
    match (from.parse::<i64>(), to.parse::<i64>()) {
        (Ok(from), Ok(to)) => Ok((from..=to).contains(&time)),
        _ => Err(Refusal::bad(format!(
            "[{asked}] is no time or span of times"
        ))),
    }
}

/// Whether the field at the dotted `path` of `shown` holds one of the words of `asked`, in any case.
fn holds(shown: &Value, path: &str, asked: &str) -> bool {
    let mut values = vec![shown];
    for part in path.split('.') {
        values = values
            .into_iter()
            .filter_map(|value| value.get(part))
            .flat_map(|value| match value {
                Value::Array(items) => items.iter().collect(),
                other => vec![other],
            })
            .collect();
    }
    let words = asked.to_lowercase();
    values.into_iter().filter_map(Value::as_str).any(|text| {
        let text = text.to_lowercase();
        words.split_whitespace().any(|word| text.contains(word))
    })
}

/// Sorts `found` as `params` say; the one that has not changed for the longest time first when they do not.
fn sort(found: &mut [(&String, &Entry)], params: Params) -> Result<(), Refusal> {
    let field = last(params, "sort_field").unwrap_or("last_updated_time_ms");
    if !SORTS.contains(&field) {
        return Err(Refusal::status(
            406,
            format!("Sort on {field} not acceptable"),
        ));
    }
    let order = |a: &Entry, b: &Entry| -> Ordering {
        let (one, other) = (&a.config, &b.config);
        match field {
            "created_time_ms" => a.created.cmp(&b.created),
            "is_enabled" => one.enabled.cmp(&other.enabled),
            "config_type" => one.body.kind().cmp(other.body.kind()),
            "name" => one.name.cmp(&other.name),
            "description" => one.description.cmp(&other.description),
            _ => a.updated.cmp(&b.updated),
        }
    };
    let descends = last(params, "sort_order") == Some("desc");
    found.sort_by(|(_, a), (_, b)| if descends { order(b, a) } else { order(a, b) });
    Ok(())
}

#[cfg(test)]
mod tests;
