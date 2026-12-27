//! The tokens that the calls of models took.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::interface::Interface;

/// The counts, and what the interfaces call them.
const OPENAI: [(&str, &str); 5] = [
    ("input_tokens", "/usage/prompt_tokens"),
    ("output_tokens", "/usage/completion_tokens"),
    ("total_tokens", "/usage/total_tokens"),
    (
        "cache_read_input_tokens",
        "/usage/prompt_tokens_details/cached_tokens",
    ),
    (
        "reasoning_tokens",
        "/usage/completion_tokens_details/reasoning_tokens",
    ),
];
const CLAUDE: [(&str, &str); 5] = [
    ("input_tokens", "/usage/inputTokens"),
    ("output_tokens", "/usage/outputTokens"),
    ("total_tokens", "/usage/totalTokens"),
    ("cache_read_input_tokens", "/usage/cacheReadInputTokens"),
    (
        "cache_creation_input_tokens",
        "/usage/cacheWriteInputTokens",
    ),
];
const GEMINI: [(&str, &str); 5] = [
    ("input_tokens", "/usageMetadata/promptTokenCount"),
    ("output_tokens", "/usageMetadata/candidatesTokenCount"),
    ("total_tokens", "/usageMetadata/totalTokenCount"),
    (
        "cache_read_input_tokens",
        "/usageMetadata/cachedContentInputTokenCount",
    ),
    ("reasoning_tokens", "/usageMetadata/thoughtsTokenCount"),
];

type Counts = BTreeMap<String, u64>;

/// The model that was called.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub url: String,
}

/// The tokens of the calls of a model, and of those that other agents made for this one.
#[derive(Debug, Clone, Default)]
pub struct Usage {
    model: Model,
    turns: Vec<(Model, Counts)>,
}

impl Usage {
    #[must_use]
    pub fn of(model: Model) -> Self {
        Self {
            model,
            turns: Vec::new(),
        }
    }

    /// Counts what `answer` says that it took.
    pub fn add(&mut self, interface: Option<Interface>, answer: &Map<String, Value>) {
        let names = match interface {
            None => return,
            Some(Interface::OpenAi | Interface::DeepSeek) => &OPENAI,
            Some(Interface::Claude) => &CLAUDE,
            Some(Interface::Gemini) => &GEMINI,
        };
        let part = if interface == Some(Interface::Gemini) {
            "usageMetadata"
        } else {
            "usage"
        };
        let Some(usage) = answer.get(part).filter(|usage| usage.is_object()) else {
            return;
        };
        let count = |path: &str| {
            usage
                .pointer(&path[part.len() + 1..])
                .and_then(Value::as_u64)
        };
        let counts = names
            .iter()
            .filter_map(|(name, path)| Some(((*name).to_owned(), count(path)?)));
        self.turns.push((self.model.clone(), counts.collect()));
    }

    /// Adds the turns of `part`, which [shows](Self::show) those of another agent.
    pub fn merge(&mut self, part: &Value) {
        let turns = part["dataAsMap"]["per_turn_usage"].as_array();
        for turn in turns.into_iter().flatten().filter_map(Value::as_object) {
            let text = |name: &str| {
                let text = turn.get(name).and_then(Value::as_str);
                text.unwrap_or_default().to_owned()
            };
            let model = Model {
                id: text("model_id"),
                name: text("model_name"),
                url: text("model_url"),
            };
            let counts = turn
                .iter()
                .filter(|(name, _)| *name != "turn")
                .filter_map(|(name, count)| Some((name.clone(), count.as_u64()?)));
            self.turns.push((model, counts.collect()));
        }
    }

    /// The part of an answer with the counts; `None` when no model said any.
    #[must_use]
    pub fn show(&self) -> Option<Value> {
        if self.turns.is_empty() {
            return None;
        }
        let row = |model: &Model, counts: &Counts, name: &str, number: usize| {
            let mut row = json!(counts);
            row["model_id"] = model.id.clone().into();
            row["model_name"] = model.name.clone().into();
            row["model_url"] = model.url.clone().into();
            row[name] = number.into();
            row
        };
        let mut models: Vec<(&Model, Counts, usize)> = Vec::new();
        for (model, counts) in &self.turns {
            let at = models.iter().position(|(known, ..)| known.id == model.id);
            let at = at.unwrap_or_else(|| {
                models.push((model, Counts::new(), 0));
                models.len() - 1
            });
            let (_, all, calls) = &mut models[at];
            *calls += 1;
            for (name, count) in counts {
                *all.entry(name.clone()).or_default() += count;
            }
        }
        let turns = self.turns.iter().zip(1..);
        let turns = turns.map(|((model, counts), at)| row(model, counts, "turn", at));
        let models = models
            .iter()
            .map(|(model, counts, calls)| row(model, counts, "call_count", *calls));
        Some(json!({"name": "token_usage", "dataAsMap": {
            "per_turn_usage": turns.collect::<Value>(),
            "per_model_usage": models.collect::<Value>(),
        }}))
    }
}

#[cfg(test)]
mod tests;
