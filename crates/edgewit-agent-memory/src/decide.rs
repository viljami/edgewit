//! What new facts change about the ones that a container knows already.

use edgewit_ml::{Refusal, fields::text};
use serde_json::{Value, json};

use crate::{
    CONTAINER, CREATED, MEMORY, NAMESPACE, OWNER, TAGS, UPDATED, Words,
    entry::Entry,
    learn::{asked, listed},
    strategy::{Sort, Strategy},
};

/// A fact that is known already.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub id: String,
    /// How much it is like a new one.
    pub score: f64,
    /// Its document without what a model made of it.
    pub document: Value,
}

impl Known {
    /// Those in the answer of a search.
    #[must_use]
    pub fn found(mut answer: Value) -> Vec<Self> {
        let hits = answer["hits"]["hits"].take();
        let Value::Array(hits) = hits else {
            return Vec::new();
        };
        let known = hits.into_iter().filter_map(|mut hit| {
            hit["_source"][MEMORY].as_str()?;
            Some(Self {
                id: hit["_id"].as_str()?.to_owned(),
                score: hit["_score"].as_f64().unwrap_or_default(),
                document: hit["_source"].take(),
            })
        });
        known.collect()
    }

    fn text(&self) -> &str {
        self.document[MEMORY].as_str().unwrap_or_default()
    }
}

/// Adds those of `found` that are not `known` yet. One that is there already keeps the higher score.
pub fn join(known: &mut Vec<Known>, found: Vec<Known>) {
    for new in found {
        match known.iter_mut().find(|known| known.id == new.id) {
            Some(known) => known.score = known.score.max(new.score),
            None => known.push(new),
        }
    }
}

/// Why the first change failed that did, in the answer of a `_bulk`.
#[must_use]
pub fn failed(answer: &Value) -> Option<String> {
    let mut items = answer["items"].as_array().into_iter().flatten();
    items.find_map(|item| {
        let mut done = item.as_object().into_iter().flatten();
        done.find_map(|(_, item)| Some(item["error"]["reason"].as_str()?.to_owned()))
    })
}

/// What the model gets that compares new `facts` with the ones `known`.
#[must_use]
pub fn ask(facts: &[String], known: &[Known]) -> Words {
    let old = known.iter().map(|known| {
        let (id, text, score) = (json!(known.id), json!(known.text()), known.score);
        format!("{{\"id\":{id},\"text\":{text},\"score\":{score}}}")
    });
    let old: Vec<_> = old.collect();
    let user = format!(
        "Analyze the following old memories and newly extracted facts, then make memory decisions:\n```json\n{{\"old_memory\":[{}],\"retrieved_facts\":{}}}\n```",
        old.join(","),
        json!(facts)
    );
    asked(include_str!("prompt/decide.txt"), user)
}

/// A change to what a container knows.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Add(String),
    /// Another text for a fact.
    Update(Known, String),
    Delete(Known),
}

/// The changes when nothing like `facts` is known.
#[must_use]
pub fn add(facts: Vec<String>) -> Vec<Change> {
    facts.into_iter().map(Change::Add).collect()
}

/// The changes in what a model `said` about the facts `known`. It can only change those: a change to any other is left out.
///
/// # Errors
///
/// It is not what the model was asked for.
pub fn read(said: &str, known: &[Known]) -> Result<Vec<Change>, Refusal> {
    let mut changes: Vec<Change> = Vec::new();
    for decision in listed(said, "memory_decision")? {
        let refused = |what: &str| Refusal::status(500, format!("The model decided {what}"));
        let fields = decision
            .as_object()
            .ok_or_else(|| refused("on no object"))?;
        let word = |name: &str| text(fields, name).map(Option::unwrap_or_default);
        let (event, new, id) = (word("event")?, word("text")?, word("id")?);
        let is_changed = changes.iter().any(|change| match change {
            Change::Add(_) => false,
            Change::Update(known, _) | Change::Delete(known) => known.id == id,
        });
        let mut known = known.iter().filter(|known| known.id == id && !is_changed);
        match event.to_ascii_uppercase().as_str() {
            "NONE" => {}
            "ADD" if new.is_empty() => return Err(refused("to add nothing")),
            "ADD" => changes.push(Change::Add(new)),
            "UPDATE" if new.is_empty() => return Err(refused("on an update to nothing")),
            "UPDATE" => {
                let known = known.next().cloned();
                changes.extend(known.map(|known| Change::Update(known, new)));
            }
            "DELETE" => changes.extend(known.next().cloned().map(Change::Delete)),
            other => return Err(refused(&format!("on [{other}]"))),
        }
    }
    Ok(changes)
}

/// Whose facts they are and where they come from.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    pub container: &'a str,
    pub owner: Option<&'a str>,
    pub strategy: &'a Strategy,
    /// What the facts belong to.
    pub space: &'a Words,
    pub entry: &'a Entry,
}

impl Source<'_> {
    /// A document with what all that comes from here has.
    fn document(&self, now: i64) -> Value {
        let mut document = json!({
            CONTAINER: self.container, NAMESPACE: self.space, "namespace_size": self.space.len(),
            CREATED: now,
        });
        if !self.entry.tags.is_empty() {
            document[TAGS] = json!(self.entry.tags);
        }
        if let Some(owner) = self.owner {
            document[OWNER] = owner.into();
        }
        document
    }

    /// The body of a `_bulk` that makes `changes`.
    #[must_use]
    pub fn bulk(&self, changes: &[Change], now: i64) -> String {
        let lines = changes.iter().map(|change| match change {
            Change::Add(fact) => {
                let mut document = self.document(now);
                document[MEMORY] = fact.as_str().into();
                document["strategy_id"] = json!(self.strategy.id);
                let sort = self.strategy.sort.unwrap_or(Sort::Semantic);
                document["strategy_type"] = sort.name().into();
                document[UPDATED] = now.into();
                format!("{}\n{document}\n", json!({"index": {}}))
            }
            Change::Update(known, fact) => {
                let mut document = known.document.clone();
                document[MEMORY] = fact.as_str().into();
                document[UPDATED] = now.into();
                format!("{}\n{document}\n", json!({"index": {"_id": known.id}}))
            }
            Change::Delete(known) => format!("{}\n", json!({"delete": {"_id": known.id}})),
        });
        lines.collect()
    }

    /// The body of a `_bulk` that keeps which `changes` were made, with the answer of [`Source::bulk`].
    #[must_use]
    pub fn history(&self, changes: &[Change], answer: &Value, now: i64) -> String {
        let items = answer["items"].as_array().into_iter().flatten();
        let items = items.map(|item| match (&item["index"], &item["delete"]) {
            (Value::Null, deleted) => deleted,
            (indexed, _) => indexed,
        });
        let made = changes
            .iter()
            .zip(items)
            .filter(|(_, item)| item["error"].is_null());
        let lines = made.map(|(change, item)| {
            let mut document = self.document(now);
            document["memory_id"] = item["_id"].clone();
            let (action, before, after) = match change {
                Change::Add(fact) => ("ADD", None, Some(fact.as_str())),
                Change::Update(known, fact) => ("UPDATE", Some(known.text()), Some(fact.as_str())),
                Change::Delete(known) => ("DELETE", Some(known.text()), None),
            };
            document["action"] = action.into();
            for (name, fact) in [("before", before), ("after", after)] {
                if let Some(fact) = fact {
                    document[name] = json!({MEMORY: fact});
                }
            }
            format!("{}\n{document}\n", json!({"index": {}}))
        });
        lines.collect()
    }

    /// The document that keeps why nothing was learned.
    #[must_use]
    pub fn failure(&self, reason: &str, now: i64) -> Value {
        let mut document = self.document(now);
        document["error"] = reason.into();
        document
    }
}

#[cfg(test)]
mod tests;
