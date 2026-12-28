//! A detector: which indices are watched, with which rules, and who is told what is found.

mod trigger;

use edgewit_alerting::{
    fields::{Fields, flag, list, object, text},
    limits,
    monitor::Monitor,
    schedule::Schedule,
};
use edgewit_core::date_render;
use edgewit_sigma::{log_type, rule::Rule};
use serde_json::{Value, json};

pub use trigger::Trigger;

use crate::{Kind, Refusal};

/// The first release with detectors.
pub const SINCE: (u64, u64) = (25, 10);

#[derive(Debug, Clone, PartialEq)]
pub struct Detector {
    pub name: String,
    /// The type of the logs.
    pub log_type: String,
    /// When it was turned on, in milliseconds since 1970; `None` while it is off.
    pub enabled: Option<i64>,
    pub schedule: Schedule,
    description: String,
    pub indices: Vec<String>,
    /// The ids of its rules.
    pub rules: Vec<String>,
    pub triggers: Vec<Trigger>,
    /// When it was last changed.
    updated: i64,
}

impl Detector {
    /// The detector in a request, at the time `now`. `make_id` gives an id to triggers and actions without one.
    ///
    /// # Errors
    ///
    /// A field is missing or cannot be used, or it needs something that Edgewit does not have.
    pub fn parse(
        body: &Value,
        now: i64,
        make_id: &mut dyn FnMut() -> String,
    ) -> Result<Self, Refusal> {
        let fields = object(body, "detector")?;
        let name = text(fields, "name")?.ok_or_else(|| Refusal::bad("Detector name is null"))?;
        let log_type = text(fields, "detector_type")?;
        let log_type = log_type.ok_or_else(|| Refusal::bad("Detector type is null"))?;
        if log_type::fields(&log_type).is_none() {
            let reason = format!("Detector cannot be created as logtype {log_type} does not exist");
            return Err(Refusal::new(400, Kind::Status, reason));
        }
        if fields.get("schedule").is_none_or(Value::is_null) {
            return Err(Refusal::bad("Detector schedule is null"));
        }
        if flag(fields, "threat_intel_enabled")? == Some(true) {
            return Err(Refusal::bad(
                "[threat_intel_enabled] is not supported by Edgewit: it has no threat intelligence",
            ));
        }
        let (description, indices, rules) = input(fields)?;
        let triggers = list(fields, "triggers")?;
        let most = limits::get().triggers;
        if triggers.len() > most {
            return Err(Refusal::bad(format!(
                "A detector has at most {most} triggers"
            )));
        }
        let triggers = triggers.iter();
        Ok(Self {
            name,
            log_type: log_type.to_lowercase(),
            enabled: flag(fields, "enabled")?.unwrap_or(true).then_some(now),
            schedule: Schedule::parse(fields.get("schedule"))?,
            description,
            indices,
            rules,
            triggers: triggers
                .map(|trigger| Trigger::parse(trigger, make_id))
                .collect::<Result<_, _>>()?,
            updated: now,
        })
    }

    /// The detector that [`Self::source`] wrote.
    ///
    /// # Errors
    ///
    /// Those of [`Self::parse`].
    pub fn read(source: &Value) -> Result<Self, Refusal> {
        let updated = source["last_update_time"].as_i64().unwrap_or(0);
        let mut detector = Self::parse(source, updated, &mut String::new)?;
        detector.enabled = source["enabled_time"].as_i64();
        Ok(detector)
    }

    /// Takes the time it was turned on from the detector it replaces, when both are on.
    #[must_use]
    pub fn replacing(mut self, before: &Self) -> Self {
        self.enabled = self.enabled.map(|now| before.enabled.unwrap_or(now));
        self
    }

    /// As it is kept, and as a search finds it.
    #[must_use]
    pub fn source(&self) -> Value {
        let rules = self.rules.iter().map(|id| json!({"id": id}));
        let triggers = self.triggers.iter().map(Trigger::render);
        json!({
            "type": "detector",
            "name": self.name,
            "detector_type": self.log_type,
            "enabled": self.enabled.is_some(),
            "enabled_time": self.enabled,
            "schedule": self.schedule.render(),
            "inputs": [{"detector_input": {
                "description": self.description,
                "indices": self.indices,
                "custom_rules": rules.collect::<Value>(),
                "pre_packaged_rules": [],
            }}],
            "triggers": triggers.collect::<Value>(),
            "last_update_time": self.updated,
            "threat_intel_enabled": false,
        })
    }

    /// The monitor that does its work. `rules` are those of its own that are there, with their ids.
    ///
    /// # Errors
    ///
    /// A name in a trigger cannot be used in a condition.
    pub fn monitor(&self, rules: &[(&str, &Rule)]) -> Result<Monitor, Refusal> {
        let queries = rules.iter().map(|(id, rule)| {
            let mut tags = vec![rule.level.clone(), self.log_type.clone()];
            tags.extend(rule.tags.iter().cloned());
            json!({
                "id": id,
                "name": rule.title,
                "query": rule.queries().join(" OR "),
                "tags": tags,
                "query_field_names": rule.fields(),
            })
        });
        let triggers = self.triggers.iter().map(Trigger::monitored);
        let monitor = json!({
            "name": self.name,
            "monitor_type": "doc_level_monitor",
            "enabled": self.enabled.is_some(),
            "enabled_time": self.enabled,
            "last_update_time": self.updated,
            "schedule": self.schedule.render(),
            "inputs": [{"doc_level_input": {
                "description": self.description,
                "indices": self.indices,
                "queries": queries.collect::<Value>(),
            }}],
            "triggers": triggers.collect::<Value>(),
        });
        Ok(Monitor::read(&monitor)?)
    }
}

/// A detector that is kept, as the API shows it: with times that people read.
#[must_use]
pub fn shown(source: &Value) -> Value {
    let mut shown = source.clone();
    if let Some(fields) = shown.as_object_mut() {
        fields.remove("type");
    }
    for name in ["enabled_time", "last_update_time"] {
        shown[name] = time(&source[name]);
    }
    shown
}

/// `at`, in milliseconds since 1970, as OpenSearch shows it; `null` without one.
pub(crate) fn time(at: &Value) -> Value {
    let at = at.as_i64();
    at.map_or(Value::Null, |at| {
        date_render::render("strict_date_time", at).into()
    })
}

/// The description, the indices and the ids of the rules of a detector.
fn input(fields: &Fields) -> Result<(String, Vec<String>, Vec<String>), Refusal> {
    let [input] = list(fields, "inputs")? else {
        return Err(Refusal::bad("A detector needs one [detector_input]"));
    };
    let input = input.get("detector_input").unwrap_or(&Value::Null);
    let input = object(input, "detector_input")?;
    if !list(input, "pre_packaged_rules")?.is_empty() {
        return Err(Refusal::bad(
            "[pre_packaged_rules] is not supported by Edgewit: it comes without rules. Add those you need with \
             POST _plugins/_security_analytics/rules and name them in [custom_rules]",
        ));
    }
    let indices = list(input, "indices")?.iter();
    let indices: Vec<String> = indices
        .filter_map(|name| Some(name.as_str()?.to_owned()))
        .collect();
    if indices.is_empty() {
        return Err(Refusal::bad("[indices] of a detector is missing"));
    }
    let mut rules: Vec<String> = Vec::new();
    for rule in list(input, "custom_rules")? {
        let id = rule["id"].as_str();
        let id = id.ok_or_else(|| Refusal::bad("A rule in [custom_rules] has no [id]"))?;
        if !rules.iter().any(|known| known == id) {
            rules.push(id.to_owned());
        }
    }
    let description = text(input, "description")?.unwrap_or_default();
    Ok((description, indices, rules))
}

#[cfg(test)]
mod tests;
