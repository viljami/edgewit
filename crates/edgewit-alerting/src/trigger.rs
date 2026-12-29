//! What a monitor looks for in its results, how bad that is, and what to do about it.

use edgewit_core::aggs::script::Condition;
use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    action::Action,
    buckets::Selector,
    condition,
    fields::{Fields, list, needed, object, script, text},
    ppl,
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
    /// Which queries a new document has to match: an alert for each that does.
    Documents {
        source: String,
        condition: condition::Condition,
    },
    /// Which monitors of a workflow have to find something: one alert.
    Monitors {
        source: String,
        condition: condition::Condition,
    },
    /// What a PPL query has to find: one alert.
    Ppl(ppl::Condition),
}

/// The names of triggers in a request.
const QUERY: &str = "query_level_trigger";
const BUCKET: &str = "bucket_level_trigger";
const DOCUMENT: &str = "document_level_trigger";
/// That of a workflow.
const CHAINED: &str = "chained_alert_trigger";
/// One that Edgewit does not have.
const REMOTE: &str = "remote_monitor_trigger";

impl Trigger {
    /// The trigger `value`: `{"query_level_trigger": {…}}`, `{"bucket_level_trigger": {…}}`, or the fields of the first
    /// without its name, as before OpenSearch. `make_id` gives an id to what has none.
    ///
    /// # Errors
    ///
    /// A field is missing, or cannot be used.
    pub fn parse(value: &Value, make_id: &mut dyn FnMut() -> String) -> Result<Self, Refusal> {
        let named = object(value, "trigger")?;
        if named.contains_key(REMOTE) {
            return Err(Refusal::bad(format!(
                "[{REMOTE}] is not supported by Edgewit: use {QUERY}, {BUCKET}, {DOCUMENT} or {}",
                ppl::TRIGGER
            )));
        }
        if let Some(fields) = named.get(ppl::TRIGGER) {
            return Self::ppl(object(fields, ppl::TRIGGER)?, make_id);
        }
        let written = [BUCKET, DOCUMENT, CHAINED, QUERY].into_iter();
        let written = written.filter_map(|kind| Some((kind, named.get(kind)?)));
        let (kind, fields) = match written.take(1).next() {
            Some((kind, fields)) => (kind, object(fields, kind)?),
            None => (QUERY, named),
        };
        let name = needed(fields, "name")?;
        let condition = fields
            .get("condition")
            .ok_or_else(|| Refusal::bad("[condition] is missing"))?;
        let condition = object(condition, "condition")?;
        let when = if kind == BUCKET {
            When::Buckets(Selector::parse(condition, &name)?)
        } else {
            let source = script(condition, "script", "painless")?
                .ok_or_else(|| Refusal::bad("[script] is missing"))?;
            let refused = |may: &str| {
                Refusal::bad(format!(
                    "The condition [{source}] of the trigger [{name}] is not supported by Edgewit: it may {may}"
                ))
            };
            if kind == DOCUMENT {
                let condition = condition::Condition::of_queries(&source);
                let may = "ask for query[id=…], query[name=…] and query[tag=…], with && || ! and parentheses, or be \
                           [return true]";
                let condition = condition.ok_or_else(|| refused(may))?;
                When::Documents { source, condition }
            } else if kind == CHAINED {
                let may = "ask for monitor[id=…], with && || ! and parentheses";
                let condition = condition::Condition::of_monitors(&source);
                let condition = condition.ok_or_else(|| refused(may))?;
                When::Monitors { source, condition }
            } else {
                let may = "use ctx.results and the rest of ctx, numbers, texts, variables, arithmetic, comparisons, \
                           && || ! ?:, if, return and Math functions";
                let condition = Condition::parse(&source).ok_or_else(|| refused(may))?;
                When::Results { source, condition }
            }
        };
        let severity = text(fields, "severity")?.unwrap_or_else(|| "1".to_owned());
        Self::with(fields, (name, severity), when, make_id)
    }

    /// The trigger with `fields` of a monitor that asks with PPL.
    fn ppl(fields: &Fields, make_id: &mut dyn FnMut() -> String) -> Result<Self, Refusal> {
        let needed = |name: &str| {
            let missing = || Refusal::bad(format!("Trigger {name} must be included"));
            text(fields, name)?.ok_or_else(missing)
        };
        let named = (needed("name")?, needed("severity")?);
        let when = When::Ppl(ppl::Condition::parse(fields)?);
        let trigger = Self::with(fields, named, when, make_id)?;
        ppl::check(fields, &trigger)?;
        Ok(trigger)
    }

    /// The trigger with the id and actions in `fields`.
    fn with(
        fields: &Fields,
        (name, severity): (String, String),
        when: When,
        make_id: &mut dyn FnMut() -> String,
    ) -> Result<Self, Refusal> {
        let id = text(fields, "id")?.filter(|id| !id.is_empty());
        let actions = list(fields, "actions")?.iter();
        Ok(Self {
            id: id.unwrap_or_else(&mut *make_id),
            name,
            severity,
            when,
            actions: actions
                .map(|action| Action::parse(action, make_id))
                .collect::<Result<_, _>>()?,
        })
    }

    #[must_use]
    pub fn render(&self) -> Value {
        let actions: Vec<Value> = self.actions.iter().map(Action::render).collect();
        let mut fields = Map::from_iter([
            ("id".to_owned(), json!(self.id)),
            ("name".to_owned(), json!(self.name)),
            ("severity".to_owned(), json!(self.severity)),
            ("actions".to_owned(), json!(actions)),
        ]);
        let script = |source| json!({"script": {"source": source, "lang": "painless"}});
        let (kind, condition) = match &self.when {
            When::Ppl(condition) => {
                condition.render(&mut fields);
                return json!({ppl::TRIGGER: fields});
            }
            When::Results { source, .. } => (QUERY, script(source)),
            When::Documents { source, .. } => (DOCUMENT, script(source)),
            When::Monitors { source, .. } => (CHAINED, script(source)),
            When::Buckets(selector) => (BUCKET, selector.render()),
        };
        fields.insert("condition".to_owned(), condition);
        json!({kind: fields})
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
