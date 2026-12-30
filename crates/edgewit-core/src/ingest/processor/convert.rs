//! `convert` (a field's value, or each value of a list, to another type) and `bytes` (`1kb` to `1024`).
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/convert/>
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/bytes/>

use std::net::IpAddr;

use serde_json::{Number, Value};

use super::{Env, Flow, Step, case::not_a_string};
use crate::{
    error::IndexError,
    ingest::{config::Config, document::Document, java},
};

/// The types `convert` converts to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Type {
    Integer,
    Long,
    Float,
    Double,
    Boolean,
    String,
    Ip,
    Auto,
}

#[derive(Debug)]
struct Convert {
    field: String,
    target: String,
    to: Type,
    ignore_missing: bool,
}

/// Parses `convert`: `field`, `type`, `target_field`, `ignore_missing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options or an unknown type.
pub fn convert(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let kind = config.string("type")?;
    let to = match kind.as_str() {
        "integer" => Type::Integer,
        "long" => Type::Long,
        "float" => Type::Float,
        "double" => Type::Double,
        "boolean" => Type::Boolean,
        "string" => Type::String,
        "ip" => Type::Ip,
        "auto" => Type::Auto,
        _ => {
            return Err(config.error(
                Some("type"),
                format!("[type] type [{kind}] not supported, cannot convert field."),
            ));
        }
    };
    let target = config
        .opt_string("target_field")?
        .unwrap_or_else(|| field.clone());
    Ok(Box::new(Convert {
        field,
        target,
        to,
        ignore_missing: config.boolean("ignore_missing", false)?,
    }))
}

impl Step for Convert {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let Some(value) = doc.get_present(&self.field, self.ignore_missing)? else {
            return Ok(Flow::Continue);
        };
        let converted = match value {
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|item| convert_one(item, self.to))
                    .collect::<Result<_, _>>()?,
            ),
            single => convert_one(single, self.to)?,
        };
        doc.set(&self.target, converted)?;
        Ok(Flow::Continue)
    }
}

fn convert_one(value: &Value, to: Type) -> Result<Value, IndexError> {
    let text = java::to_string(value);
    let unable =
        |kind: &str| IndexError::illegal_argument(format!("unable to convert [{text}] to {kind}"));
    match to {
        Type::Integer => integer(&text)
            .filter(|int| i32::try_from(*int).is_ok())
            .map(Value::from)
            .ok_or_else(|| unable("integer")),
        Type::Long => integer(&text)
            .map(Value::from)
            .ok_or_else(|| unable("long")),
        Type::Float => float(&text)
            .map(Value::Number)
            .ok_or_else(|| unable("float")),
        Type::Double => double(&text)
            .map(Value::Number)
            .ok_or_else(|| unable("double")),
        Type::Boolean => boolean(&text).map(Value::Bool).ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "[{text}] is not a boolean value, cannot convert to boolean"
            ))
        }),
        Type::String => Ok(Value::String(text)),
        Type::Ip => match value {
            Value::String(ip) if ip.parse::<IpAddr>().is_ok() => Ok(value.clone()),
            _ => Err(IndexError::illegal_argument(format!(
                "[{text}] is not a valid ipv4/ipv6 address"
            ))),
        },
        Type::Auto => Ok(match value {
            Value::String(text) => boolean(text)
                .map(Value::Bool)
                .or_else(|| integer(text).map(Value::from))
                .or_else(|| float(text).map(Value::Number))
                .unwrap_or_else(|| value.clone()),
            other => other.clone(),
        }),
    }
}

/// A whole number as Java's `Long.decode` reads it: decimal, or hexadecimal after `0x`, `0X` or `#`.
fn integer(text: &str) -> Option<i64> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let magnitude = if let Some(hex) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
        .or_else(|| digits.strip_prefix('#'))
    {
        i64::from_str_radix(hex, 16).ok()?
    } else if digits.bytes().all(|byte| byte.is_ascii_digit()) && !digits.is_empty() {
        digits.parse().ok()?
    } else {
        return None;
    };
    Some(if negative { -magnitude } else { magnitude })
}

/// A number as Java's `Float.parseFloat` reads it, written as its shortest decimal.
fn float(text: &str) -> Option<Number> {
    let float: f32 = java_decimal(text)?.parse().ok()?;
    let shortest: f64 = float.to_string().parse().ok()?;
    Number::from_f64(shortest)
}

fn double(text: &str) -> Option<Number> {
    Number::from_f64(java_decimal(text)?.parse().ok()?)
}

/// `text` without the surrounding whitespace and the `f` or `d` suffix Java allows, if it is a decimal number.
fn java_decimal(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    let number = trimmed
        .strip_suffix(['f', 'F', 'd', 'D'])
        .unwrap_or(trimmed);
    number
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'+' | b'e' | b'E'))
        .then_some(number)
        .filter(|number| !number.is_empty())
}

fn boolean(text: &str) -> Option<bool> {
    if text.eq_ignore_ascii_case("true") {
        Some(true)
    } else if text.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

#[derive(Debug)]
struct Bytes {
    field: String,
    target: String,
    ignore_missing: bool,
}

/// Parses `bytes`: `field`, `target_field`, `ignore_missing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options.
pub fn bytes(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    let target = config
        .opt_string("target_field")?
        .unwrap_or_else(|| field.clone());
    Ok(Box::new(Bytes {
        field,
        target,
        ignore_missing: config.boolean("ignore_missing", false)?,
    }))
}

impl Step for Bytes {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let Some(value) = doc.get_present(&self.field, self.ignore_missing)? else {
            return Ok(Flow::Continue);
        };
        let Value::String(text) = value else {
            return Err(not_a_string(&self.field, value));
        };
        let size = byte_size(text)?;
        doc.set(&self.target, Value::from(size))?;
        Ok(Flow::Continue)
    }
}

/// A byte size as OpenSearch's `ByteSizeValue` reads it: a whole number and a unit (`b`, `k`/`kb` up to `p`/`pb`).
///
/// # Errors
///
/// 400 for any other text.
pub fn byte_size(text: &str) -> Result<i64, IndexError> {
    const UNITS: [(&str, i64); 11] = [
        ("kb", 1 << 10),
        ("mb", 1 << 20),
        ("gb", 1 << 30),
        ("tb", 1 << 40),
        ("pb", 1 << 50),
        ("k", 1 << 10),
        ("m", 1 << 20),
        ("g", 1 << 30),
        ("t", 1 << 40),
        ("p", 1 << 50),
        ("b", 1),
    ];
    let lower = text.trim().to_lowercase();
    let unrecognized = || {
        IndexError::parse(format!(
            "failed to parse setting [Ingest Field] with value [{text}] as a size in bytes: unit is missing or unrecognized"
        ))
    };
    if lower == "-1" || lower == "0" {
        return lower.parse().map_err(|_| unrecognized());
    }
    let (number, factor) = UNITS
        .iter()
        .find_map(|(unit, factor)| {
            lower
                .strip_suffix(unit)
                .map(|number| (number.trim(), *factor))
        })
        .ok_or_else(unrecognized)?;
    if let Ok(whole) = number.parse::<i64>() {
        return whole.checked_mul(factor).ok_or_else(unrecognized);
    }
    if number.parse::<f64>().is_ok() {
        return Err(IndexError::parse(format!(
            "Failed to parse bytes value [{text}]. Fractional bytes values have been deprecated since Legacy 6.2. \
             Use non-fractional bytes values instead: found for setting [Ingest Field]"
        )));
    }
    Err(IndexError::parse(format!("failed to parse [{text}]")))
}

#[cfg(test)]
mod tests;
