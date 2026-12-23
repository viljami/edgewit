//! What a trigger does when it fires: it sends a message to a notification channel.

use serde_json::{Value, json};

use crate::{
    Refusal,
    fields::{Fields, flag, list, needed, object, script, text},
    template::Template,
};

#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub id: String,
    pub name: String,
    /// The notification channel.
    pub channel: String,
    pub message: Template,
    pub subject: Option<Template>,
    pub throttled: bool,
    /// How many minutes pass, at least, between two messages about one alert.
    pub throttle: Option<i64>,
    pub policy: Option<Policy>,
}

/// How often an action of a bucket-level trigger runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Policy {
    /// Once for all buckets.
    PerExecution,
    /// Once for each bucket whose alert is one of these.
    PerAlert(Vec<Category>),
}

/// What a run found out about an alert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    New,
    Deduped,
    Completed,
}

impl Category {
    const NAMES: [(&'static str, Self); 3] = [
        ("NEW", Self::New),
        ("DEDUPED", Self::Deduped),
        ("COMPLETED", Self::Completed),
    ];

    fn name(self) -> &'static str {
        let found = Self::NAMES.iter().find(|(_, category)| *category == self);
        found.map_or("", |(name, _)| name)
    }
}

impl Action {
    /// The action `value`; `make_id` gives it an id when it has none.
    ///
    /// # Errors
    ///
    /// A field is missing, or cannot be used.
    pub fn parse(value: &Value, make_id: &mut dyn FnMut() -> String) -> Result<Self, Refusal> {
        let action = object(value, "action")?;
        let template = |name| -> Result<Option<Template>, Refusal> {
            script(action, name, "mustache")?
                .map(|source| Template::parse(&source))
                .transpose()
        };
        let throttled = flag(action, "throttle_enabled")?.unwrap_or(false);
        let throttle = throttle(action)?;
        if throttled && throttle.is_none() {
            return Err(Refusal::bad(
                "Action throttle enabled but not set throttle value",
            ));
        }
        Ok(Self {
            id: text(action, "id")?
                .filter(|id| !id.is_empty())
                .unwrap_or_else(make_id),
            name: needed(action, "name")?,
            channel: needed(action, "destination_id")?,
            message: template("message_template")?
                .ok_or_else(|| Refusal::bad("[message_template] is missing"))?,
            subject: template("subject_template")?,
            throttled,
            throttle,
            policy: policy(action)?,
        })
    }

    #[must_use]
    pub fn render(&self) -> Value {
        let mustache = |template: &Template| json!({"source": template.source, "lang": "mustache"});
        let mut action = json!({
            "id": self.id,
            "name": self.name,
            "destination_id": self.channel,
            "message_template": mustache(&self.message),
            "throttle_enabled": self.throttled,
        });
        if let Some(subject) = &self.subject {
            action["subject_template"] = mustache(subject);
        }
        if let Some(minutes) = self.throttle {
            action["throttle"] = json!({"value": minutes, "unit": "MINUTES"});
        }
        if let Some(policy) = &self.policy {
            let scope = match policy {
                Policy::PerExecution => json!({"per_execution": {}}),
                Policy::PerAlert(categories) => {
                    let names: Vec<&str> = categories.iter().map(|one| one.name()).collect();
                    json!({"per_alert": {"actionable_alerts": names}})
                }
            };
            action["action_execution_policy"] = json!({"action_execution_scope": scope});
        }
        action
    }

    /// Whether the message waits, because the last one about the alert went at `last`.
    #[must_use]
    pub fn waits(&self, last: Option<i64>, now: i64) -> bool {
        let wait = self.throttle.filter(|_| self.throttled).unwrap_or(0) * 60_000;
        last.is_some_and(|last| now < last.saturating_add(wait))
    }
}

fn throttle(action: &Fields) -> Result<Option<i64>, Refusal> {
    let Some(value) = action.get("throttle").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let throttle = object(value, "throttle")?;
    let unit = text(throttle, "unit")?.unwrap_or_default();
    if !unit.eq_ignore_ascii_case("MINUTES") {
        return Err(Refusal::bad("Only support MINUTES throttle unit currently"));
    }
    let minutes = throttle.get("value").and_then(Value::as_i64).unwrap_or(0);
    if minutes <= 0 {
        return Err(Refusal::bad("Can only set positive throttle period"));
    }
    if minutes > 1440 {
        return Err(Refusal::bad(
            "The current throttle value must be at most 1440 minutes",
        ));
    }
    Ok(Some(minutes))
}

fn policy(action: &Fields) -> Result<Option<Policy>, Refusal> {
    let Some(value) = action
        .get("action_execution_policy")
        .filter(|value| !value.is_null())
    else {
        return Ok(None);
    };
    let scope = object(&value["action_execution_scope"], "action_execution_scope")?;
    if scope.contains_key("per_execution") {
        return Ok(Some(Policy::PerExecution));
    }
    let per_alert = scope
        .get("per_alert")
        .ok_or_else(|| Refusal::bad("Invalid action execution scope"))?;
    let named = list(object(per_alert, "per_alert")?, "actionable_alerts")?.iter();
    let categories = named.map(|name| {
        let found = Category::NAMES
            .iter()
            .find(|(known, _)| Some(*known) == name.as_str());
        found
            .map(|(_, category)| *category)
            .ok_or_else(|| Refusal::bad(format!("Actionable alert category {name} is not known")))
    });
    Ok(Some(Policy::PerAlert(
        categories.collect::<Result<_, _>>()?,
    )))
}

#[cfg(test)]
mod tests;
