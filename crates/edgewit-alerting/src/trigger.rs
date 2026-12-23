//! What a monitor looks for in its results, how bad that is, and what to do about it.

use edgewit_core::aggs::script::Condition;
use serde_json::{Value, json};

use crate::{
    Refusal,
    action::Action,
    buckets::Selector,
    fields::{list, needed, object, script, text},
};

#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    pub id: String,
    pub name: String,
    pub severity: String,
    pub when: When,
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum When {
    /// A script over the whole result: one alert.
    Results {
        source: String,
        condition: Condition,
    },
    /// A script over each bucket: an alert for each that it picks.
    Buckets(Selector),
}

/// The names of triggers in a request, of which Edgewit has the first two.
const QUERY: &str = "query_level_trigger";
const BUCKET: &str = "bucket_level_trigger";
const OTHERS: &[&str] = &[
    "document_level_trigger",
    "chained_alert_trigger",
    "ppl_trigger",
    "remote_monitor_trigger",
];

impl Trigger {
    /// The trigger `value`: `{"query_level_trigger": {…}}`, `{"bucket_level_trigger": {…}}`, or the fields of the first
    /// without its name, as before OpenSearch. `make_id` gives an id to what has none.
    ///
    /// # Errors
    ///
    /// A field is missing, or cannot be used.
    pub fn parse(value: &Value, make_id: &mut dyn FnMut() -> String) -> Result<Self, Refusal> {
        let named = object(value, "trigger")?;
        if let Some(name) = OTHERS.iter().find(|name| named.contains_key(**name)) {
            return Err(Refusal::bad(format!(
                "[{name}] is not supported by Edgewit: use {QUERY} or {BUCKET}"
            )));
        }
        let (fields, by_bucket) = match (named.get(QUERY), named.get(BUCKET)) {
            (_, Some(fields)) => (object(fields, BUCKET)?, true),
            (Some(fields), None) => (object(fields, QUERY)?, false),
            (None, None) => (named, false),
        };
        let name = needed(fields, "name")?;
        let condition = fields
            .get("condition")
            .ok_or_else(|| Refusal::bad("[condition] is missing"))?;
        let condition = object(condition, "condition")?;
        let when = if by_bucket {
            When::Buckets(Selector::parse(condition, &name)?)
        } else {
            let source = script(condition, "script", "painless")?
                .ok_or_else(|| Refusal::bad("[script] is missing"))?;
            let condition = Condition::parse(&source).ok_or_else(|| {
                Refusal::bad(format!(
                    "The condition [{source}] of the trigger [{name}] is not supported by Edgewit: it may use \
                     ctx.results and the rest of ctx, numbers, texts, variables, arithmetic, comparisons, && || ! ?:, \
                     if, return and Math functions"
                ))
            })?;
            When::Results { source, condition }
        };
        let id = text(fields, "id")?.filter(|id| !id.is_empty());
        let actions = list(fields, "actions")?.iter();
        Ok(Self {
            id: id.unwrap_or_else(&mut *make_id),
            name,
            severity: text(fields, "severity")?.unwrap_or_else(|| "1".to_owned()),
            when,
            actions: actions
                .map(|action| Action::parse(action, make_id))
                .collect::<Result<_, _>>()?,
        })
    }

    #[must_use]
    pub fn render(&self) -> Value {
        let (kind, condition) = match &self.when {
            When::Results { source, .. } => (
                QUERY,
                json!({"script": {"source": source, "lang": "painless"}}),
            ),
            When::Buckets(selector) => (BUCKET, selector.render()),
        };
        let actions: Vec<Value> = self.actions.iter().map(Action::render).collect();
        json!({kind: {
            "id": self.id,
            "name": self.name,
            "severity": self.severity,
            "condition": condition,
            "actions": actions,
        }})
    }

    /// What messages can say about the trigger: `ctx.trigger`.
    #[must_use]
    pub fn model(&self) -> Value {
        let mut trigger = self.render();
        let mut fields = trigger
            .as_object_mut()
            .and_then(|named| named.values_mut().next())
            .map(Value::take)
            .unwrap_or_default();
        fields["actions"] = self
            .actions
            .iter()
            .map(|action| {
                json!({
                    "id": action.id,
                    "name": action.name,
                    "destination_id": action.channel,
                    "throttle_enabled": action.throttled,
                })
            })
            .collect();
        fields
    }
}

#[cfg(test)]
mod tests;
