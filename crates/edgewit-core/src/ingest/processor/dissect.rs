//! `dissect`: splits a string field on the delimiters of a pattern and sets the fields its keys name.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/dissect/>

use serde_json::Value;

use super::{Env, Flow, Step, case::not_a_string};
use crate::{
    error::IndexError,
    ingest::{config::Config, dissect::Dissect, document::Document},
};

#[derive(Debug)]
struct DissectStep {
    field: String,
    dissect: Dissect,
    ignore_missing: bool,
}

/// Parses `dissect`: `field`, `pattern`, `append_separator`, `ignore_missing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options, and its `exception` for a pattern that does not parse.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let pattern = config.string("pattern")?;
    let separator = config.opt_string("append_separator")?.unwrap_or_default();
    let ignore_missing = config.boolean("ignore_missing", false)?;
    let dissect = Dissect::new(&pattern, &separator).map_err(|error| config.wrap(error))?;
    Ok(Box::new(DissectStep {
        field,
        dissect,
        ignore_missing,
    }))
}

impl Step for DissectStep {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let Some(value) = doc.get_present(&self.field, self.ignore_missing)? else {
            return Ok(Flow::Continue);
        };
        let Value::String(text) = value else {
            return Err(not_a_string(&self.field, value));
        };
        for (field, value) in self.dissect.parse(&text.clone())? {
            doc.set(&field, Value::String(value))?;
        }
        Ok(Flow::Continue)
    }
}
