//! `grok`: matches a string field against grok `patterns` (the first that matches wins) and sets the fields their
//! named captures name, with `pattern_definitions` added to the built-in bank and `trace_match` recording which
//! pattern matched in `_ingest._grok_match_index`.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/grok/>

use serde_json::Value;

use super::{Env, Flow, Step, case::not_a_string};
use crate::{
    error::IndexError,
    ingest::{config::Config, document::Document, grok::Grok},
};

const MATCH_KEY: &str = "_ingest._grok_match_index";

#[derive(Debug)]
struct GrokStep {
    field: String,
    grok: Grok,
    trace_match: bool,
    patterns: usize,
    ignore_missing: bool,
}

/// Parses `grok`: `field`, `patterns`, `pattern_definitions`, `trace_match`, `ignore_missing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options, an empty list of patterns, or patterns that do not compile.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let patterns = config.list("patterns")?;
    if patterns.is_empty() {
        return Err(config.error(
            Some("patterns"),
            "[patterns] List of patterns must not be empty",
        ));
    }
    let definitions = config.opt_map("pattern_definitions")?;
    let trace_match = config.boolean("trace_match", false)?;
    let ignore_missing = config.boolean("ignore_missing", false)?;
    let mut bank = (*crate::ingest::grok::builtin()).clone();
    let custom = definitions.is_some();
    for (name, pattern) in definitions.into_iter().flatten() {
        bank.insert(name, crate::ingest::java::to_string(&pattern));
    }
    let grok = Grok::new(&combine(&patterns, trace_match), &bank, custom).map_err(|reason| {
        config.error(
            Some("patterns"),
            format!(
                "[patterns] Invalid regex pattern found in: [{}]. {reason}",
                patterns.join(", ")
            ),
        )
    })?;
    Ok(Box::new(GrokStep {
        field,
        grok,
        trace_match,
        patterns: patterns.len(),
        ignore_missing,
    }))
}

/// One expression for all `patterns`, each in its own group, which `trace_match` names after its position.
fn combine(patterns: &[String], trace_match: bool) -> String {
    if let [only] = patterns {
        return only.clone();
    }
    patterns
        .iter()
        .enumerate()
        .map(|(index, pattern)| {
            if trace_match {
                format!("(?<{MATCH_KEY}.{index}>{pattern})")
            } else {
                format!("(?:{pattern})")
            }
        })
        .collect::<Vec<_>>()
        .join("|")
}

impl Step for GrokStep {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let Some(value) = doc.get_present(&self.field, self.ignore_missing)? else {
            return Ok(Flow::Continue);
        };
        let Value::String(text) = value else {
            return Err(not_a_string(&self.field, value));
        };
        let text = text.clone();
        let fields = self.grok.captures(&text)?.ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "Provided Grok expressions do not match field value: [{text}]"
            ))
        })?;
        let mut matched = "0".to_owned();
        for (field, value) in fields {
            if let Some(index) = field
                .strip_prefix(MATCH_KEY)
                .and_then(|rest| rest.strip_prefix('.'))
            {
                index.clone_into(&mut matched);
                continue;
            }
            doc.set(&field, value)?;
        }
        if self.trace_match {
            let index = if self.patterns > 1 {
                matched
            } else {
                "0".to_owned()
            };
            doc.set(MATCH_KEY, Value::String(index))?;
        }
        Ok(Flow::Continue)
    }
}

#[cfg(test)]
mod tests;
