//! Processors that change a string, or each string of a list: `lowercase`, `uppercase`, `trim` and `urldecode`,
//! with `target_field` and `ignore_missing` as OpenSearch's `AbstractStringProcessor` has them.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/lowercase/>

use serde_json::Value;

use super::{Env, Flow, Step};
use crate::{
    error::IndexError,
    ingest::{config::Config, document::Document, java},
};

/// A change of one string.
pub type Change = Box<dyn Fn(&str) -> Result<String, IndexError> + Send + Sync>;

/// A processor that changes a string field.
pub struct Strings {
    field: String,
    target: String,
    ignore_missing: bool,
    change: Change,
}

impl std::fmt::Debug for Strings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Strings")
            .field("field", &self.field)
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

impl Strings {
    /// Reads `field`, `target_field` and `ignore_missing`, for a processor that changes strings with `change`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `parse_exception` for missing options.
    pub fn parse(config: &mut Config, change: Change) -> Result<Self, IndexError> {
        let field = config.string("field")?;
        let target = config
            .opt_string("target_field")?
            .unwrap_or_else(|| field.clone());
        Ok(Self {
            field,
            target,
            ignore_missing: config.boolean("ignore_missing", false)?,
            change,
        })
    }
}

/// Parses `lowercase`, `uppercase`, `trim` or `urldecode`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let change: Change = match config.kind() {
        "lowercase" => Box::new(|text: &str| Ok(text.to_lowercase())),
        "uppercase" => Box::new(|text: &str| Ok(text.to_uppercase())),
        "trim" => Box::new(|text: &str| Ok(text.trim().to_owned())),
        _ => Box::new(url_decode),
    };
    Ok(Box::new(Strings::parse(config, change)?))
}

impl Step for Strings {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let Some(value) = doc.get_present(&self.field, self.ignore_missing)? else {
            return Ok(Flow::Continue);
        };
        let changed = match value {
            Value::String(text) => Value::String((self.change)(text)?),
            Value::Array(items) => {
                let mut changed = Vec::with_capacity(items.len());
                for item in items {
                    let Value::String(text) = item else {
                        return Err(IndexError::illegal_argument(format!(
                            "value [{}] of type [{}] in list field [{}] cannot be cast to [java.lang.String]",
                            java::to_string(item),
                            java::type_name(item),
                            self.field
                        )));
                    };
                    changed.push(Value::String((self.change)(text)?));
                }
                Value::Array(changed)
            }
            other => return Err(not_a_string(&self.field, other)),
        };
        doc.set(&self.target, changed)?;
        Ok(Flow::Continue)
    }
}

/// OpenSearch's error for a field that should hold a string.
#[must_use]
pub fn not_a_string(field: &str, value: &Value) -> IndexError {
    IndexError::illegal_argument(format!(
        "field [{field}] of type [{}] cannot be cast to [java.lang.String]",
        java::type_name(value)
    ))
}

/// `text` decoded as Java's `URLDecoder` decodes UTF-8: `%XX` escapes, and `+` for a space.
///
/// # Errors
///
/// 400 for a `%` without two hexadecimal digits.
pub fn url_decode(text: &str) -> Result<String, IndexError> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = bytes
                    .get(at + 1..at + 3)
                    .and_then(|hex| std::str::from_utf8(hex).ok())
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                    .ok_or_else(|| not_escaped(&text[at + 1..]))?;
                out.push(hex);
                at += 2;
            }
            byte => out.push(byte),
        }
        at += 1;
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Java's error for `%` before `rest`.
fn not_escaped(rest: &str) -> IndexError {
    let mut digits = rest.encode_utf16();
    let (Some(first), Some(second)) = (digits.next(), digits.next()) else {
        let why = "URLDecoder: Incomplete trailing escape (%) pattern";
        return IndexError::illegal_argument(why);
    };
    let is_digit =
        |unit: &u16| char::from_u32(u32::from(*unit)).is_some_and(|sign| sign.is_ascii_hexdigit());
    let wrong = if is_digit(&first) { second } else { first };
    let sign = char::from_u32(u32::from(wrong)).unwrap_or('?');
    IndexError::illegal_argument(format!(
        "URLDecoder: Illegal hex characters in escape (%) pattern - not a hexadecimal digit: \"{sign}\" = {wrong}"
    ))
}

#[cfg(test)]
mod tests;
