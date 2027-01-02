//! The models that `semantic` fields may have.

use serde_json::{Map, Value};

use crate::error::IndexError;

/// The functions of models that embed texts.
const DENSE: &str = "TEXT_EMBEDDING";
const KINDS: [&str; 3] = ["SPARSE_ENCODING", "SPARSE_TOKENIZE", DENSE];
const REMOTE: &str = "REMOTE";

/// What OpenSearch says to do about a model that changed under its field.
const ADVICE: &str = "After updating the model, you must update the semantic field in the index mapping with the new model ID. \
    If the model ID remains the same, you still need to send an update mapping request that includes the semantic field to \
    ensure the latest model configuration is applied.";

/// A model as `GET /_plugins/_ml/models/{id}` shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Model {
    pub id: String,
    pub name: String,
    /// Its `algorithm`, in capitals.
    pub function: String,
    pub config: Option<Map<String, Value>>,
}

impl Model {
    /// Reads `shown`.
    #[must_use]
    pub fn read(id: &str, shown: &Value) -> Self {
        let text = |name: &str| shown[name].as_str().unwrap_or_default().to_owned();
        Self {
            id: id.to_owned(),
            name: text("name"),
            function: text("algorithm").to_uppercase(),
            config: shown["model_config"].as_object().cloned(),
        }
    }

    fn said(&self) -> String {
        let said = self
            .config
            .as_ref()
            .and_then(|config| config.get("model_type"));
        said.and_then(Value::as_str).unwrap_or("null").to_owned()
    }

    /// Whether it makes vectors, and not words with weights.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception`, when a mapping names it, for one that does neither.
    pub fn is_dense(&self) -> Result<bool, IndexError> {
        let id = &self.id;
        if self.function != REMOTE {
            if KINDS.contains(&&*self.function) {
                return Ok(self.function == DENSE);
            }
            return Err(IndexError::illegal_argument(format!(
                "The algorithm {} of the model {id} is not supported in the semantic field. Supported algorithms: [{},{REMOTE}].",
                self.function,
                KINDS.join(",")
            )));
        }
        if self.config.is_none() {
            return Err(IndexError::illegal_argument(format!(
                "Model config is null for the remote model {id}."
            )));
        }
        let said = self.said();
        let kind = said.to_uppercase();
        if KINDS.contains(&&*kind) {
            return Ok(kind == DENSE);
        }
        Err(IndexError::illegal_argument(format!(
            "The model type {said} of the model {id} is not supported in the semantic field. Supported remote model types: [{}]",
            KINDS.join(",")
        )))
    }

    /// What a document says its model is.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception`, when a document gets there, for a model that embeds nothing.
    pub fn kind(&self) -> Result<String, IndexError> {
        let id = &self.id;
        let known = KINDS.join(",");
        if self.function != REMOTE {
            if KINDS.contains(&&*self.function) {
                return Ok(self.function.clone());
            }
            return Err(IndexError::illegal_argument(format!(
                "Semantic field cannot support the function name {} with the model id {id}. It should be one of \
                 [{known},{REMOTE}]. {ADVICE}",
                self.function
            )));
        }
        if self.config.is_none() {
            return Err(IndexError::illegal_argument(format!(
                "Model config is required for the remote model {id} used for semantic fields. {ADVICE}"
            )));
        }
        let said = self.said();
        let kind = said.to_uppercase();
        if KINDS.contains(&&*kind) {
            return Ok(format!("{REMOTE}_{kind}"));
        }
        Err(IndexError::illegal_argument(format!(
            "Semantic field cannot support the remote model type {said} with the model id {id}. It should be one of [{known}]. \
             {ADVICE}"
        )))
    }
}
