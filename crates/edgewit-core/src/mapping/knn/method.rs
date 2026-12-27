//! A `knn_vector` field's `method`: the structure that OpenSearch builds to find near vectors.
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/knn-methods-engines/>

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{ENGINES, invalid, space_named};
use crate::{analysis::params, error::IndexError, vector::Space};

const FLAT: &str = "flat";

/// The parameters of `hnsw` that are whole numbers above 0.
const NUMBERS: [&str; 3] = ["m", "ef_construction", "ef_search"];

/// What it is called and tuned with. Edgewit follows its `space_type` alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Method {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<Space>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub parameters: Map<String, Value>,
}

impl Method {
    /// Reads `{"name": "hnsw", "engine": "faiss", "space_type": "l2", "parameters": {…}}`.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a missing or unknown name, and for a value that a parameter does not take.
    pub fn parse(value: &Value) -> Result<Self, IndexError> {
        let Some(given) = value.as_object() else {
            return Err(IndexError::mapper_parsing(
                "Unable to parse mapping into KNNMethodContext. Object not of type \"Map\"",
            ));
        };
        let mut method = Self {
            name: String::new(),
            engine: None,
            space: None,
            parameters: Map::new(),
        };
        for (key, value) in given {
            let text = params::text(value);
            match key.as_str() {
                "name" => method.name = text,
                "engine" if !ENGINES.contains(&text.as_str()) => {
                    return Err(IndexError::mapper_parsing(format!(
                        "Invalid engine: {text}"
                    )));
                }
                "engine" if text == "nmslib" => {
                    return Err(IndexError::illegal_argument(
                        "nmslib engine is deprecated in OpenSearch  and cannot be used for new index creation in \
                         OpenSearch from  3.0.0.",
                    ));
                }
                "engine" => method.engine = Some(text),
                "space_type" => method.space = Some(space_named(&text)?),
                "parameters" => match value {
                    Value::Null => {}
                    Value::Object(parameters) => method.parameters.clone_from(parameters),
                    _ => {
                        return Err(IndexError::mapper_parsing(
                            "Unable to parse parameters for main method component",
                        ));
                    }
                },
                _ => {
                    return Err(IndexError::mapper_parsing(format!(
                        "Invalid parameter: {key}"
                    )));
                }
            }
        }
        match method.name.as_str() {
            "" => Err(IndexError::mapper_parsing("name needs to be set")),
            "hnsw" | "ivf" | FLAT => Ok(method),
            name => Err(IndexError::illegal_argument(format!(
                "Invalid method name: {name}"
            ))),
        }
    }

    #[must_use]
    pub fn is_flat(&self) -> bool {
        self.name == FLAT
    }

    /// Checks what it is tuned with, on a field that may have a `mode` or a `compression_level` too.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a parameter that it does not have or a value that does not fit, and for a method that learns from
    /// a sample of the vectors first.
    pub fn check(&self, is_tuned: bool) -> Result<(), IndexError> {
        if self.name == "ivf" {
            return Err(invalid("\"method\" requires training."));
        }
        if self.is_flat() {
            return if is_tuned {
                Err(invalid("\"mode\" is not supported for the \"flat\" method"))
            } else {
                Ok(())
            };
        }
        for (name, value) in &self.parameters {
            if name == "encoder" {
                continue;
            }
            if !NUMBERS.contains(&name.as_str()) {
                return Err(invalid(&format!("Unknown parameter '{name}' found")));
            }
            let Some(number) = value.as_i64() else {
                return Err(invalid(&format!(
                    "value is not an instance of Integer for Integer parameter [{name}]."
                )));
            };
            if number < 1 {
                return Err(invalid(&format!(
                    "parameter validation failed for Integer parameter [{name}]."
                )));
            }
        }
        Ok(())
    }

    /// The method as `GET` shows it, on a field whose space is `space`.
    #[must_use]
    pub fn render(&self, space: Space) -> Value {
        let mut out = json!({
            "name": self.name,
            "space_type": space.name(),
            "parameters": self.parameters,
        });
        match &self.engine {
            Some(engine) => out["engine"] = engine.as_str().into(),
            None if !self.is_flat() => out["engine"] = "faiss".into(),
            None => {}
        }
        out
    }
}
