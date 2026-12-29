//! What a run leaves behind, written with one `_bulk`: alerts, findings, those that belong together, and how far it looked.

use std::collections::BTreeMap;

use axum::{Router, http::Method};
use edgewit_alerting::{
    alert::{self, Alert, State},
    documents::{
        finding::{self, Finding},
        position::{self, Positions},
    },
    limits,
};
use edgewit_core::engine::Engine;
use edgewit_siem::correlation::{self, Pair};
use serde_json::{Value, json};

use super::{OF_MONITORS, Shelf, histories, history_at};
use crate::{
    internal::{Failed, send},
    security::audit::now_millis,
};

/// The lines of the `_bulk`, and the indices they need with their settings and mappings.
pub struct Lines {
    shelf: &'static Shelf,
    text: String,
    indices: BTreeMap<String, Value>,
}

impl Lines {
    /// None yet. The alerts and findings are for `shelf`.
    pub fn on(shelf: &'static Shelf) -> Self {
        Self {
            shelf,
            text: String::new(),
            indices: BTreeMap::new(),
        }
    }

    /// The alerts `after` that were not `before`; those that are over move into the history. Without one those that ended
    /// are deleted, and the others stay.
    pub fn alerts(&mut self, before: &[Alert], after: &[Alert], now: i64) -> Result<(), Failed> {
        let keeps_history = limits::get().alerts.enabled;
        for alert in after.iter().filter(|alert| !before.contains(alert)) {
            let mut index = self.shelf.open.to_owned();
            let has_ended = matches!(alert.state, State::Completed | State::Deleted);
            if keeps_history && alert.is_over() {
                self.remove(self.shelf.open, &alert.id);
                index = self.shelf.history_at(now);
            } else if has_ended {
                self.remove(self.shelf.open, &alert.id);
                continue;
            }
            let document = serde_json::to_value(alert).map_err(Failed::without_answer)?;
            self.put(&index, alert::index, &alert.id, &document);
        }
        Ok(())
    }

    pub fn findings(&mut self, findings: &[Finding], now: i64) {
        let index = self.shelf.findings_at(now);
        for finding in findings {
            self.put(&index, finding::index, &finding.id, &finding.body);
        }
    }

    /// Findings that belong together.
    pub fn pairs<'a>(&mut self, pairs: impl IntoIterator<Item = &'a Pair>, now: i64) {
        let index = history_at(correlation::HISTORY, now);
        for pair in pairs {
            self.put(&index, correlation::index, &pair.id(), &pair.render());
        }
    }

    /// How far the monitor `id` looked.
    pub fn positions(&mut self, id: &str, positions: &Positions) {
        self.put(
            position::INDEX,
            position::index,
            &Positions::id(id),
            &positions.render(id),
        );
    }

    /// Forgets how far the monitor `id` looked.
    pub fn no_positions(&mut self, id: &str) {
        self.remove(position::INDEX, &Positions::id(id));
    }

    fn put(&mut self, index: &str, definition: fn() -> Value, id: &str, document: &Value) {
        if !self.indices.contains_key(index) {
            self.indices.insert(index.to_owned(), definition());
        }
        self.line(&json!({"index": {"_index": index, "_id": id}}));
        self.line(document);
    }

    fn remove(&mut self, index: &str, id: &str) {
        self.line(&json!({"delete": {"_index": index, "_id": id}}));
    }

    fn line(&mut self, value: &Value) {
        self.text.push_str(&value.to_string());
        self.text.push('\n');
    }

    /// Writes them, and makes the indices that are not there.
    ///
    /// # Errors
    ///
    /// An index cannot be made, or a document not be written.
    pub async fn write(self, api: &Router, engine: &Engine) -> Result<(), Failed> {
        if self.text.is_empty() {
            return Ok(());
        }
        for (name, definition) in &self.indices {
            create(api, engine, name, definition).await?;
        }
        let path = "/_bulk?refresh=true";
        let lines = Value::String(self.text);
        let answer = send(api.clone(), Method::POST, path, Some(&lines)).await?;
        let items = answer["items"].as_array().into_iter().flatten();
        let mut errors = items.filter_map(|item| item["index"]["error"]["reason"].as_str());
        errors
            .next()
            .map_or(Ok(()), |error| Err(Failed::without_answer(error)))
    }
}

impl Default for Lines {
    /// Those of monitors.
    fn default() -> Self {
        Self::on(&OF_MONITORS)
    }
}

/// Makes the index `name` unless it is there, with all its fields. For the alias of a history that is its newest index.
pub async fn create(
    api: &Router,
    engine: &Engine,
    name: &str,
    definition: &Value,
) -> Result<(), Failed> {
    let mut written = None;
    if let Some(history) = histories::of(name) {
        if history.written(engine).is_none() {
            let definition = definition.clone();
            history.begin(api, engine, definition, now_millis()).await?;
        }
        written = history.written(engine);
        if written.is_none() {
            return Ok(());
        }
    }
    let name = written.as_deref().unwrap_or(name);
    if let Some(index) = engine.catalog().get(name) {
        // One from before there were workflows, monitors that ask with PPL, or alerts about other clusters.
        let ours = &definition["mappings"]["properties"];
        let theirs = &index.mappings.render()["properties"];
        let lacks = |field: &str| ours.get(field).is_some() && theirs.get(field).is_none();
        if ["workflow_id", "query_results", "clusters"]
            .into_iter()
            .any(lacks)
        {
            let path = format!("/{name}/_mapping");
            let added = json!({"properties": ours});
            send(api.clone(), Method::PUT, &path, Some(&added)).await?;
        }
        return Ok(());
    }
    let path = format!("/{name}");
    match send(api.clone(), Method::PUT, &path, Some(definition)).await {
        Err(failed) if !failed.reason.contains("already exists") => Err(failed),
        _ => Ok(()),
    }
}
