//! How OpenSearch, a Java program, names and prints JSON values in ingest messages and templates: a number that fits
//! 32 bits is a `java.lang.Integer`, a double prints as `1.5` or `1.0E20`, a map as `{k=v}` in
//! the order of a `HashMap`.

use serde_json::{Number, Value};

use crate::{
    error::{ErrorKind, IndexError},
    java_hash,
};

/// The Java class of `value` as OpenSearch's ingest messages name it.
#[must_use]
pub fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "java.lang.Boolean",
        Value::Number(number) => number_type(number),
        Value::String(_) => "java.lang.String",
        Value::Array(_) => "java.util.ArrayList",
        Value::Object(_) => "java.util.HashMap",
    }
}

fn number_type(number: &Number) -> &'static str {
    if let Some(int) = number.as_i64() {
        if i32::try_from(int).is_ok() {
            "java.lang.Integer"
        } else {
            "java.lang.Long"
        }
    } else if number.is_u64() {
        "java.math.BigInteger"
    } else {
        "java.lang.Double"
    }
}

/// `value` as Java's `toString` prints it: strings as they are, `null`, doubles as Java writes them, lists as
/// `[a, b]` and maps as `{k=v}`.
#[must_use]
pub fn to_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number_string(number),
        Value::String(text) => text.clone(),
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(to_string).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(map) => {
            let entries: Vec<String> = java_hash::entries(map)
                .into_iter()
                .map(|(key, value)| format!("{key}={}", to_string(value)))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
    }
}

fn number_string(number: &Number) -> String {
    match number.as_f64() {
        Some(double) if !number.is_i64() && !number.is_u64() => double_string(double),
        _ => number.to_string(),
    }
}

/// A double as Java's `Double.toString` writes it: plain from 10^-3 up to 10^7, else `d.dddE±n`, always with a
/// fraction digit.
#[must_use]
pub fn double_string(double: f64) -> String {
    if double.is_nan() {
        return "NaN".to_owned();
    }
    if double.is_infinite() {
        return if double > 0.0 {
            "Infinity"
        } else {
            "-Infinity"
        }
        .to_owned();
    }
    let magnitude = double.abs();
    if magnitude == 0.0 || (1e-3..1e7).contains(&magnitude) {
        let plain = format!("{double}");
        if plain.contains('.') {
            plain
        } else {
            format!("{plain}.0")
        }
    } else {
        let scientific = format!("{double:e}");
        let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
        if mantissa.contains('.') {
            format!("{mantissa}E{exponent}")
        } else {
            format!("{mantissa}.0E{exponent}")
        }
    }
}

/// `text` as Java's `Double.parseDouble` reads a decimal: around it whitespace, after it an optional `f` or `d`.
///
/// # Errors
///
/// Java's `NumberFormatException`: `empty String`, or `For input string: "text"`.
pub fn parse_double(text: &str) -> Result<f64, IndexError> {
    parse_decimal(text)
}

/// `text` as Java's `Float.parseFloat` reads it, like [`parse_double`].
///
/// # Errors
///
/// Those of [`parse_double`].
pub fn parse_float(text: &str) -> Result<f32, IndexError> {
    parse_decimal(text)
}

fn parse_decimal<T: std::str::FromStr>(text: &str) -> Result<T, IndexError> {
    let trimmed = text.trim_matches(|ch: char| ch <= ' ');
    if trimmed.is_empty() {
        return Err(IndexError::of(
            ErrorKind::NumberFormatException,
            "empty String",
        ));
    }
    let number = trimmed
        .strip_suffix(['f', 'F', 'd', 'D'])
        .unwrap_or(trimmed);
    let decimal = number
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'+' | b'e' | b'E'))
        && number.bytes().any(|byte| byte.is_ascii_digit());
    decimal
        .then(|| number.parse().ok())
        .flatten()
        .ok_or_else(|| IndexError::number_format(text))
}

#[cfg(test)]
mod tests;
