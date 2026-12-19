//! `set` and `append`: a field gets a value, which may hold templates.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/set/>
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/append/>

use serde_json::Value;

use super::{Env, Flow, Step};
use crate::{
    error::IndexError,
    ingest::{
        config::Config,
        document::Document,
        mustache::{Template, ValueSource},
    },
};

/// Where `set` takes its value from.
#[derive(Debug)]
enum Source {
    Value(ValueSource),
    Field(String),
}

#[derive(Debug)]
struct Set {
    field: Template,
    source: Source,
    replace: bool,
    ignore_empty: bool,
}

/// Parses `set`: `field`, and `value` or `copy_from`; `override` (default true), `ignore_empty_value`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing or conflicting options.
pub fn set(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.template("field")?;
    let copy_from = config.opt_string("copy_from")?;
    let source = match copy_from {
        Some(from) => {
            if config.take("value").is_some() {
                return Err(config.error(
                    Some("copy_from"),
                    "[copy_from] cannot set both `copy_from` and `value` in the same processor",
                ));
            }
            Source::Field(from)
        }
        None => Source::Value(config.value_source("value")?),
    };
    let replace = config.boolean("override", true)?;
    let ignore_empty = config.boolean("ignore_empty_value", false)?;
    // `media_type` picks how templates escape; OpenSearch's default, JSON, is the only one Edgewit writes.
    config.opt_string("media_type")?;
    Ok(Box::new(Set {
        field,
        source,
        replace,
        ignore_empty,
    }))
}

impl Step for Set {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let field = self.field.render(doc);
        if !self.replace && doc.get(&field).is_ok_and(|value| !value.is_null()) {
            return Ok(Flow::Continue);
        }
        let value = match &self.source {
            Source::Value(value) => value.render(doc),
            Source::Field(from) => doc.get(from)?.clone(),
        };
        if self.ignore_empty && is_empty(&value) {
            return Ok(Flow::Continue);
        }
        doc.set(&field, value)?;
        Ok(Flow::Continue)
    }
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        _ => false,
    }
}

#[derive(Debug)]
struct Append {
    field: Template,
    value: ValueSource,
    duplicates: bool,
}

/// Parses `append`: `field`, `value`, `allow_duplicates` (default true).
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options.
pub fn append(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    Ok(Box::new(Append {
        field: config.template("field")?,
        value: config.value_source("value")?,
        duplicates: config.boolean("allow_duplicates", true)?,
    }))
}

impl Step for Append {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let field = self.field.render(doc);
        let value = self.value.render(doc);
        doc.append(&field, value, self.duplicates)?;
        Ok(Flow::Continue)
    }
}

#[cfg(test)]
mod tests;
