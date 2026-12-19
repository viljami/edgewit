//! Processors on lists: `split` (a string into a list, at a Java regular expression), `join` and `sort`.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/split/>
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/join/>
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/sort/>

use std::cmp::Ordering;

use fancy_regex::Regex;

use serde_json::Value;

use super::{Env, Flow, Step, case::not_a_string, text::regex};
use crate::{
    error::IndexError,
    ingest::{config::Config, document::Document, java},
};

#[derive(Debug)]
struct Split {
    field: String,
    target: String,
    separator: Regex,
    ignore_missing: bool,
    preserve_trailing: bool,
}

/// Parses `split`: `field`, `separator`, `target_field`, `ignore_missing`, `preserve_trailing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options or a separator that does not compile.
pub fn split(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let separator = regex(config, "separator")?;
    let target = config
        .opt_string("target_field")?
        .unwrap_or_else(|| field.clone());
    Ok(Box::new(Split {
        field,
        target,
        separator,
        ignore_missing: config.boolean("ignore_missing", false)?,
        preserve_trailing: config.boolean("preserve_trailing", false)?,
    }))
}

impl Step for Split {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let Some(value) = doc.get_present(&self.field, self.ignore_missing)? else {
            return Ok(Flow::Continue);
        };
        let Value::String(text) = value else {
            return Err(not_a_string(&self.field, value));
        };
        let parts = java_split(&self.separator, text, None, self.preserve_trailing)?;
        doc.set(
            &self.target,
            Value::Array(parts.into_iter().map(Value::from).collect()),
        )?;
        Ok(Flow::Continue)
    }
}

/// `text` split as Java's `String.split` splits it: no empty first part for a match of nothing at the start, at
/// most `limit` parts when given, and no empty parts at the end unless `trailing` or a `limit`.
pub(super) fn java_split(
    separator: &Regex,
    text: &str,
    limit: Option<usize>,
    trailing: bool,
) -> Result<Vec<String>, IndexError> {
    let mut parts = Vec::new();
    let mut last = 0;
    for found in separator.find_iter(text) {
        let found = found.map_err(|error| IndexError::illegal_argument(error.to_string()))?;
        if found.end() == 0 {
            continue;
        }
        if limit.is_some_and(|limit| parts.len() + 1 >= limit) {
            break;
        }
        parts.push(text[last..found.start()].to_owned());
        last = found.end();
    }
    parts.push(text[last..].to_owned());
    if !trailing && limit.is_none() {
        while parts.len() > 1 && parts.last().is_some_and(String::is_empty) {
            parts.pop();
        }
    }
    Ok(parts)
}

/// OpenSearch's error for a field that should hold a list.
fn not_a_list(field: &str, value: &Value) -> IndexError {
    IndexError::illegal_argument(format!(
        "field [{field}] of type [{}] cannot be cast to [java.util.List]",
        java::type_name(value)
    ))
}

#[derive(Debug)]
struct Join {
    field: String,
    target: String,
    separator: String,
}

/// Parses `join`: `field`, `separator`, `target_field`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options.
pub fn join(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let separator = config.string("separator")?;
    let target = config
        .opt_string("target_field")?
        .unwrap_or_else(|| field.clone());
    Ok(Box::new(Join {
        field,
        target,
        separator,
    }))
}

impl Step for Join {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let value = doc.get(&self.field)?;
        let Value::Array(items) = value else {
            return Err(not_a_list(&self.field, value));
        };
        let joined: Vec<String> = items.iter().map(java::to_string).collect();
        doc.set(&self.target, Value::String(joined.join(&self.separator)))?;
        Ok(Flow::Continue)
    }
}

#[derive(Debug)]
struct Sort {
    field: String,
    target: String,
    descending: bool,
}

/// Parses `sort`: `field`, `order` (`asc` or `desc`), `target_field`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for a missing field or an unknown order.
pub fn sort(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let order = config
        .opt_string("order")?
        .unwrap_or_else(|| "asc".to_owned());
    let descending = match order.as_str() {
        "asc" => false,
        "desc" => true,
        _ => {
            return Err(config.error(
                Some("order"),
                format!(
                    "[order] Sort direction [{order}] not recognized. Valid values are: [asc, desc]"
                ),
            ));
        }
    };
    let target = config
        .opt_string("target_field")?
        .unwrap_or_else(|| field.clone());
    Ok(Box::new(Sort {
        field,
        target,
        descending,
    }))
}

impl Step for Sort {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let value = doc.get(&self.field)?;
        let Value::Array(items) = value else {
            return Err(not_a_list(&self.field, value));
        };
        let mut items = items.clone();
        let mixed = items
            .windows(2)
            .any(|pair| kind(&pair[0]) != kind(&pair[1]));
        if mixed {
            return Err(IndexError::illegal_argument(format!(
                "field [{}] holds values of different types, which cannot be sorted",
                self.field
            )));
        }
        items.sort_by(compare);
        if self.descending {
            items.reverse();
        }
        doc.set(&self.target, Value::Array(items))?;
        Ok(Flow::Continue)
    }
}

/// Which values compare with each other: numbers with numbers, strings with strings.
fn kind(value: &Value) -> u8 {
    match value {
        Value::Number(_) => 0,
        Value::String(_) => 1,
        Value::Bool(_) => 2,
        _ => 3,
    }
}

fn compare(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => left
            .as_f64()
            .unwrap_or_default()
            .total_cmp(&right.as_f64().unwrap_or_default()),
        (Value::String(left), Value::String(right)) => java_order(left, right),
        (Value::Bool(left), Value::Bool(right)) => left.cmp(right),
        _ => Ordering::Equal,
    }
}

/// Strings in Java's order: by UTF-16 code unit.
fn java_order(left: &str, right: &str) -> Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

#[cfg(test)]
mod tests;
