//! `json`: reads JSON text in a field into an object, list or value, in `target_field` or, with `add_to_root`, into
//! the document's top level.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/json/>

use serde_json::Value;

use super::{Env, Flow, Step};
use crate::{
    error::IndexError,
    ingest::{config::Config, document::Document, java},
};

#[derive(Debug)]
struct Json {
    field: String,
    target: String,
    add_to_root: bool,
}

/// Parses `json`: `field`, `target_field`, `add_to_root`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for a missing field, or a target field with `add_to_root`.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let target = config.opt_string("target_field")?;
    let add_to_root = config.boolean("add_to_root", false)?;
    if add_to_root && target.is_some() {
        return Err(config.error(
            Some("target_field"),
            "[target_field] Cannot set a target field while also setting `add_to_root` to true",
        ));
    }
    Ok(Box::new(Json {
        target: target.unwrap_or_else(|| field.clone()),
        field,
        add_to_root,
    }))
}

impl Step for Json {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let value = doc.get(&self.field)?;
        let parsed = match value {
            Value::Null => Value::Null,
            other => {
                let text = java::to_string(other);
                // OpenSearch reads the first JSON value and ignores what follows it.
                serde_json::Deserializer::from_str(&text)
                    .into_iter::<Value>()
                    .next()
                    .unwrap_or(Ok(Value::Null))
                    .map_err(|error| {
                        IndexError::illegal_argument(format!("JsonParseException: {error}"))
                    })?
            }
        };
        if self.add_to_root {
            let Value::Object(map) = parsed else {
                return Err(IndexError::illegal_argument(
                    "cannot add non-map fields to root of document",
                ));
            };
            doc.ctx_mut().extend(map);
        } else {
            doc.set(&self.target, parsed)?;
        }
        Ok(Flow::Continue)
    }
}

#[cfg(test)]
mod tests;
