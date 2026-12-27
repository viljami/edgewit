//! What is kept of a model, as a document with OpenSearch's fields, and how it is shown.

use serde_json::{Value, json};

use super::{Trained, Training};

/// The mappings of the index with the models, which are OpenSearch's.
pub const MAPPINGS: &str = include_str!("model/mappings.json");

/// Whether a model can be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Created,
    Failed,
}

/// A model, trained or not.
#[derive(Debug, Clone, PartialEq)]
pub struct Model<'a> {
    pub id: &'a str,
    pub training: &'a Training,
    /// Why there is none.
    pub failure: Option<String>,
    /// When it was asked for.
    pub timestamp: String,
    /// The node that trained it.
    pub node: &'a str,
    /// The version of OpenSearch that it is like.
    pub version: &'a str,
}

impl Model<'_> {
    #[must_use]
    pub fn state(&self) -> State {
        match self.failure {
            None => State::Created,
            Some(_) => State::Failed,
        }
    }

    /// What a field takes from it.
    #[must_use]
    pub fn trained(&self) -> Trained {
        let vectors = self.training.vectors;
        Trained {
            dimension: vectors.dimension,
            data_type: vectors.data_type,
            space: vectors.space,
            sketched: self.training.definition.is_sketched(),
        }
    }

    /// The document that is kept of it.
    #[must_use]
    pub fn document(&self) -> Value {
        let Training {
            vectors,
            definition,
            ..
        } = self.training;
        let state = match self.state() {
            State::Created => "created",
            State::Failed => "failed",
        };
        let mut document = json!({
            "model_id": self.id,
            "engine": "faiss",
            "space_type": vectors.space.name(),
            "dimension": vectors.dimension,
            "data_type": vectors.data_type.name().to_uppercase(),
            "state": state,
            "timestamp": self.timestamp,
            "description": self.training.description,
            "error": self.failure.as_deref().unwrap_or_default(),
            // There is nothing learned to keep.
            "model_blob": "",
            "training_node_assignment": self.node,
            "model_definition": definition.shown().to_string(),
            "model_version": self.version,
        });
        if let Some(level) = definition.level {
            document["compression_level"] = level.into();
        }
        if let Some(on_disk) = self.training.on_disk {
            document["mode"] = if on_disk { "on_disk" } else { "in_memory" }.into();
        }
        document
    }
}

/// The model that `document` keeps, as `GET` shows it.
#[must_use]
pub fn shown(mut document: Value) -> Value {
    let definition = document["model_definition"].as_str();
    let definition: Option<Value> =
        definition.and_then(|definition| serde_json::from_str(definition).ok());
    if let Some(definition) = definition {
        document["model_definition"] = definition;
    }
    if let Some(data_type) = document["data_type"].as_str().map(str::to_lowercase) {
        document["data_type"] = data_type.into();
    }
    document
}

#[cfg(test)]
mod tests;
