//! A trigger of a detector: which rules somebody is told about.

use edgewit_alerting::{
    action::Action,
    fields::{Fields, list, needed, object, text},
};
use serde_json::{Value, json};

use crate::Refusal;

/// What a trigger looks at.
const RULES: &str = "rules";

#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    id: String,
    name: String,
    severity: String,
    /// What a rule has to be, each unless it is empty: of these types of logs,
    types: Vec<String>,
    /// one of these rules,
    ids: Vec<String>,
    /// of one of these levels,
    levels: Vec<String>,
    /// with one of these tags.
    tags: Vec<String>,
    actions: Vec<Action>,
}

impl Trigger {
    pub(super) fn parse(
        value: &Value,
        make_id: &mut dyn FnMut() -> String,
    ) -> Result<Self, Refusal> {
        let fields = object(value, "trigger")?;
        if texts(fields, "detection_types")?
            .iter()
            .any(|kind| kind != RULES)
        {
            return Err(Refusal::bad(format!(
                "[detection_types] of a trigger can only be [{RULES}] in Edgewit"
            )));
        }
        let id = text(fields, "id")?.filter(|id| !id.is_empty());
        let actions = list(fields, "actions")?.iter();
        Ok(Self {
            id: id.unwrap_or_else(&mut *make_id),
            name: needed(fields, "name")?,
            severity: needed(fields, "severity")?,
            types: texts(fields, "types")?,
            ids: texts(fields, "ids")?,
            levels: texts(fields, "sev_levels")?,
            tags: texts(fields, "tags")?,
            actions: actions
                .map(|action| Action::parse(action, make_id))
                .collect::<Result<_, _>>()?,
        })
    }

    pub(super) fn render(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "severity": self.severity,
            "types": self.types,
            "ids": self.ids,
            "sev_levels": self.levels,
            "tags": self.tags,
            "actions": self.actions.iter().map(Action::render).collect::<Value>(),
            "detection_types": [RULES],
        })
    }

    /// The trigger of the monitor.
    pub(super) fn monitored(&self) -> Value {
        json!({"document_level_trigger": {
            "id": self.id,
            "name": self.name,
            "severity": self.severity,
            "condition": {"script": {"source": self.condition(), "lang": "painless"}},
            "actions": self.actions.iter().map(Action::render).collect::<Value>(),
        }})
    }

    /// The types, ids, levels and tags as the condition of a monitor.
    fn condition(&self) -> String {
        let asked = [
            ("tag", &self.types),
            ("id", &self.ids),
            ("tag", &self.levels),
            ("tag", &self.tags),
        ];
        let asked = asked.into_iter().filter(|(_, names)| !names.is_empty());
        let asked: Vec<String> = asked
            .map(|(part, names)| {
                let names = names.iter();
                let names: Vec<String> =
                    names.map(|name| format!("query[{part}={name}]")).collect();
                format!("({})", names.join(" || "))
            })
            .collect();
        if asked.is_empty() {
            return "return true".to_owned();
        }
        asked.join(" && ")
    }
}

/// The texts of the list `name`.
fn texts(fields: &Fields, name: &str) -> Result<Vec<String>, Refusal> {
    let texts = list(fields, name)?.iter().map(|value| {
        let text = value.as_str().map(str::to_owned);
        text.ok_or_else(|| Refusal::bad(format!("[{name}] must be a list of texts")))
    });
    texts.collect()
}

#[cfg(test)]
mod tests;
