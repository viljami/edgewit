//! `foreach`: runs one processor on each element of a list, which it reads and writes as `_ingest._value`.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/foreach/>

use serde_json::Value;

use super::{Env, Flow, Processor, Step, run_all};
use crate::{
    error::IndexError,
    ingest::{config::Config, document::Document, geo::Databases, java},
};

#[derive(Debug)]
struct ForEach {
    field: String,
    processor: Vec<Processor>,
    ignore_missing: bool,
}

/// Parses `foreach`: `field`, `processor` (one processor), `ignore_missing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options or a processor that does not parse.
pub fn parse(config: &mut Config, databases: &Databases) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let processor = match config.take("processor") {
        Some(Value::Object(map)) if map.len() == 1 => map
            .iter()
            .map(|(kind, options)| super::parse(kind, options, databases))
            .collect::<Result<_, _>>()?,
        Some(Value::Object(_)) => {
            return Err(config.error(
                Some("processor"),
                "[processor] Must specify exactly one processor type",
            ));
        }
        Some(other) => {
            return Err(config.error(
                Some("processor"),
                format!(
                    "[processor] property isn't a map, but of type [{}]",
                    java::type_name(&other)
                ),
            ));
        }
        None => {
            return Err(config.error(
                Some("processor"),
                "[processor] required property is missing",
            ));
        }
    };
    Ok(Box::new(ForEach {
        field,
        processor,
        ignore_missing: config.boolean("ignore_missing", false)?,
    }))
}

impl Step for ForEach {
    fn run(&self, doc: &mut Document, env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let Some(value) = doc.get_present(&self.field, self.ignore_missing)? else {
            return Ok(Flow::Continue);
        };
        let Value::Array(items) = value.clone() else {
            return Err(IndexError::illegal_argument(format!(
                "field [{}] of type [{}] cannot be cast to [java.util.List]",
                self.field,
                java::type_name(value)
            )));
        };
        let previous = doc.ingest().get("_value").cloned().unwrap_or(Value::Null);
        // The processor's own runs do not show in a verbose `_simulate`: only `foreach` does.
        let trace = env.trace.take();
        let mut changed = Vec::with_capacity(items.len());
        let mut outcome = Ok(Flow::Continue);
        for item in items {
            doc.ingest_mut().insert("_value".into(), item);
            match run_all(&self.processor, &[], doc, env) {
                Ok(Flow::Continue) => {
                    changed.push(doc.ingest_mut().remove("_value").unwrap_or(Value::Null));
                }
                Ok(Flow::Drop) => {
                    outcome = Ok(Flow::Drop);
                    break;
                }
                Ok(Flow::Split(_)) => {
                    let refused = "a document cannot be split in a [foreach] processor";
                    outcome = Err(IndexError::illegal_argument(refused));
                    break;
                }
                Err(failure) => {
                    outcome = Err(failure.error);
                    break;
                }
            }
        }
        env.trace = trace;
        doc.ingest_mut().insert("_value".into(), previous);
        if outcome == Ok(Flow::Continue) {
            doc.set(&self.field, Value::Array(changed))?;
        }
        outcome
    }
}

#[cfg(test)]
mod tests;
