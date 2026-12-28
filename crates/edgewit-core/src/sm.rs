//! Snapshot management (ADR 0072): policies that take snapshots on a schedule and delete old ones, parsed, refused
//! and rendered as OpenSearch's index-management plugin does.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/snapshots/sm-api/>

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{aggs::zone::Zone, error::IndexError, ism::SCHEMA_VERSION, java_time::Pattern, units};

pub mod cron;
pub mod run;
pub mod schedule;
pub mod store;

use schedule::Schedule;

/// The date in a snapshot name when the policy names no `date_format`.
pub const DEFAULT_DATE_FORMAT: &str = "yyyy-MM-dd'T'HH:mm:ss";

/// The characters a policy name, which prefixes its snapshots' names, may not hold, as OpenSearch lists them.
const INVALID_CHARS: &str = "[ , \", *, \\, <, |, ,, >, /, ?]";

/// A snapshot management policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Policy {
    pub name: String,
    pub description: Option<String>,
    pub creation: Option<Creation>,
    pub deletion: Option<Deletion>,
    pub snapshot_config: Map<String, Value>,
    pub enabled: bool,
    pub last_updated_time: i64,
    pub enabled_time: Option<i64>,
    /// When the policy's job was first scheduled: the start of its one-minute interval.
    pub schedule_start: i64,
    pub notification: Option<Value>,
    /// The backend roles of who wrote it. None while security was off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owners: Option<Vec<String>>,
}

/// When snapshots are taken.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Creation {
    pub schedule: Value,
    pub time_limit: Option<String>,
}

/// When and which snapshots are deleted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Deletion {
    pub schedule: Value,
    pub max_age: Option<String>,
    pub min_count: u64,
    pub max_count: Option<u64>,
    pub time_limit: Option<String>,
    pub snapshot_pattern: Option<String>,
}

impl Policy {
    /// The policy `name` that the body `body` describes, written at `now` (epoch milliseconds).
    ///
    /// # Errors
    ///
    /// An `illegal_argument_exception` with OpenSearch's reason for a body it refuses.
    pub fn parse(name: &str, body: &Value, now: i64) -> Result<Self, IndexError> {
        let Some(fields) = body.as_object() else {
            return Err(IndexError::illegal_argument(
                "The request body must be a JSON object",
            ));
        };
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let creation = fields.get("creation").map(parse_creation).transpose()?;
        let mut deletion = fields.get("deletion").map(parse_deletion).transpose()?;
        if let Some(deletion) = deletion.as_mut()
            && deletion.schedule.is_null()
        {
            let Some(creation) = &creation else {
                return Err(IndexError::illegal_argument(
                    "Schedule not provided for neither deletion policy nor creation policy",
                ));
            };
            deletion.schedule = creation.schedule.clone();
        }
        let Some(Value::Object(snapshot_config)) = fields.get("snapshot_config") else {
            return Err(IndexError::illegal_argument(
                "snapshot_config field must not be null",
            ));
        };
        if let Some(format) = snapshot_config.get("date_format").and_then(Value::as_str)
            && Pattern::new(format).is_none()
        {
            return Err(IndexError::illegal_argument(format!(
                "Please provide a valid date format. Unknown pattern letter in [{format}]"
            )));
        }
        if creation.is_none() && deletion.is_none() {
            return Err(IndexError::illegal_argument(
                "Must provide either creation or deletion configuration.",
            ));
        }
        if snapshot_config
            .get("repository")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
        {
            return Err(IndexError::illegal_argument(
                "Must provide the repository in snapshot config.",
            ));
        }
        for (schedule, workflow) in [
            (
                creation.as_ref().map(|creation| &creation.schedule),
                "creation",
            ),
            (
                deletion.as_ref().map(|deletion| &deletion.schedule),
                "deletion",
            ),
        ] {
            if let Some(schedule) = schedule
                && Schedule::parse(schedule)?.next_after(now).is_none()
            {
                return Err(IndexError::illegal_argument(format!(
                    "Next execution time from the {workflow} schedule is null, please provide a valid cron expression."
                )));
            }
        }
        let enabled = fields
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        Ok(Self {
            name: name.to_owned(),
            description: fields.get("description").and_then(text),
            creation,
            deletion,
            snapshot_config: snapshot_config.clone(),
            enabled,
            last_updated_time: now,
            enabled_time: enabled.then_some(now),
            schedule_start: now,
            notification: fields
                .get("notification")
                .filter(|value| !value.is_null())
                .cloned(),
            owners: None,
        })
    }

    /// The `sm_policy` object.
    #[must_use]
    pub fn render(&self) -> Value {
        let mut out = Map::new();
        out.insert("name".to_owned(), json!(self.name));
        if let Some(description) = &self.description {
            out.insert("description".to_owned(), json!(description));
        }
        out.insert("schema_version".to_owned(), json!(SCHEMA_VERSION));
        if let Some(creation) = &self.creation {
            let mut rendered = json!({"schedule": creation.schedule});
            if let Some(limit) = &creation.time_limit {
                rendered["time_limit"] = json!(limit);
            }
            out.insert("creation".to_owned(), rendered);
        }
        if let Some(deletion) = &self.deletion {
            let mut condition = Map::new();
            if let Some(max_age) = &deletion.max_age {
                condition.insert("max_age".to_owned(), json!(max_age));
            }
            condition.insert("min_count".to_owned(), json!(deletion.min_count));
            if let Some(max_count) = deletion.max_count {
                condition.insert("max_count".to_owned(), json!(max_count));
            }
            let mut rendered = json!({"schedule": deletion.schedule, "condition": condition});
            if let Some(limit) = &deletion.time_limit {
                rendered["time_limit"] = json!(limit);
            }
            if let Some(pattern) = &deletion.snapshot_pattern {
                rendered["snapshot_pattern"] = json!(pattern);
            }
            out.insert("deletion".to_owned(), rendered);
        }
        out.insert(
            "snapshot_config".to_owned(),
            Value::Object(self.snapshot_config.clone()),
        );
        out.insert(
            "schedule".to_owned(),
            json!({"interval": {"start_time": self.schedule_start, "period": 1, "unit": "Minutes"}}),
        );
        out.insert("enabled".to_owned(), json!(self.enabled));
        out.insert(
            "last_updated_time".to_owned(),
            json!(self.last_updated_time),
        );
        if let Some(enabled_time) = self.enabled_time {
            out.insert("enabled_time".to_owned(), json!(enabled_time));
        }
        if let Some(notification) = &self.notification {
            out.insert("notification".to_owned(), notification.clone());
        }
        Value::Object(out)
    }

    /// The policy's repository.
    #[must_use]
    pub fn repository(&self) -> &str {
        self.snapshot_config
            .get("repository")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }
}

fn parse_creation(value: &Value) -> Result<Creation, IndexError> {
    let schedule = value
        .get("schedule")
        .filter(|schedule| !schedule.is_null())
        .ok_or_else(|| IndexError::illegal_argument("schedule field must not be null"))?;
    Schedule::parse(schedule)?;
    Ok(Creation {
        schedule: schedule.clone(),
        time_limit: time_limit(value)?,
    })
}

fn parse_deletion(value: &Value) -> Result<Deletion, IndexError> {
    let schedule = value.get("schedule").cloned().unwrap_or(Value::Null);
    if !schedule.is_null() {
        Schedule::parse(&schedule)?;
    }
    let Some(condition) = value
        .get("condition")
        .filter(|condition| condition.is_object())
    else {
        return Err(IndexError::illegal_argument("condition must not be null."));
    };
    let max_age = match condition.get("max_age") {
        None | Some(Value::Null) => None,
        Some(age) => Some(time_value("max_age", age)?),
    };
    let count = |key: &str| condition.get(key).and_then(Value::as_i64);
    let min_count = count("min_count").unwrap_or(1);
    let max_count = count("max_count");
    if max_age.is_none() && max_count.is_none() {
        return Err(IndexError::illegal_argument(
            "Please provide max_age or max_count.",
        ));
    }
    if min_count <= 0 {
        return Err(IndexError::illegal_argument(
            "min_count should be bigger than 0.",
        ));
    }
    if max_count.is_some_and(|max_count| max_count - min_count <= 0) {
        return Err(IndexError::illegal_argument(
            "max_count should be bigger than min_count.",
        ));
    }
    Ok(Deletion {
        schedule,
        max_age,
        min_count: min_count.unsigned_abs(),
        max_count: max_count.map(i64::unsigned_abs),
        time_limit: time_limit(value)?,
        snapshot_pattern: value
            .get("snapshot_pattern")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

fn time_limit(value: &Value) -> Result<Option<String>, IndexError> {
    match value.get("time_limit") {
        None | Some(Value::Null) => Ok(None),
        Some(limit) => time_value("time_limit", limit).map(Some),
    }
}

/// A time value such as `7d`, as given.
fn time_value(key: &str, value: &Value) -> Result<String, IndexError> {
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    units::given_ms(&text).map(|_| text.clone()).ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "failed to parse setting [{key}] with value [{text}] as a time value: unit is missing or unrecognized"
        ))
    })
}

/// Refuses a policy name that cannot prefix a snapshot name, with every reason OpenSearch gives, one per line.
///
/// # Errors
///
/// An `illegal_argument_exception` listing the reasons.
pub fn validate_name(name: &str) -> Result<(), IndexError> {
    let mut reasons = Vec::new();
    if name.is_empty() {
        reasons.push("Policy name cannot be empty.".to_owned());
    }
    if name.contains(' ') {
        reasons.push("Policy name must not contain whitespace.".to_owned());
    }
    if name.contains(',') {
        reasons.push("Policy name must not contain ','.".to_owned());
    }
    if name.contains('#') {
        reasons.push("Policy name must not contain '#'.".to_owned());
    }
    if name.starts_with('_') {
        reasons.push("Policy name must not start with '_'.".to_owned());
    }
    if name.to_lowercase() != name {
        reasons.push("Policy name must be lowercase.".to_owned());
    }
    if name.chars().any(|c| {
        matches!(
            c,
            '\\' | '/' | '*' | '?' | '"' | '<' | '>' | '|' | ' ' | ','
        )
    }) {
        reasons.push(format!(
            "Policy name must not contain the following characters {INVALID_CHARS}."
        ));
    }
    if reasons.is_empty() {
        Ok(())
    } else {
        Err(IndexError::illegal_argument(reasons.join("\n")))
    }
}

/// The name of a snapshot the policy takes at `now`: the policy's name, the date in its format and time zone,
/// lower-cased, and eight random letters or digits.
#[must_use]
pub fn snapshot_name(policy: &Policy, now: i64, random: &str) -> String {
    let format = policy
        .snapshot_config
        .get("date_format")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_DATE_FORMAT);
    let zone = policy
        .snapshot_config
        .get("date_format_timezone")
        .and_then(Value::as_str)
        .and_then(|zone| jiff::tz::TimeZone::get(zone).ok())
        .map_or(Zone::UTC, Zone::Named);
    let date = Pattern::new(format).map_or_else(String::new, |pattern| pattern.format(now, &zone));
    format!("{}-{}-{random}", policy.name, date.to_lowercase())
}

/// Eight random lowercase letters and digits: the end of a snapshot name.
///
/// # Errors
///
/// When the system has no randomness.
pub fn random_suffix() -> std::io::Result<String> {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut bytes = [0_u8; 8];
    getrandom::fill(&mut bytes).map_err(std::io::Error::other)?;
    Ok(bytes
        .iter()
        .map(|byte| char::from(CHARS[usize::from(*byte) % CHARS.len()]))
        .collect())
}

#[cfg(test)]
mod tests;
