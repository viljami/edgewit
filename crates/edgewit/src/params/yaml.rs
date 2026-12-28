//! JSON as YAML in the block style that OpenSearch writes (ADR 0419): texts in double quotes, lists at the level of
//! their name.

use std::fmt::Write;

use serde_json::Value;

/// The words that YAML 1.1 reads as a flag or as nothing, in any case.
const WORDS: [&str; 9] = ["false", "n", "no", "null", "off", "on", "true", "y", "yes"];

/// The longest name on the line of its value.
const LONGEST: usize = 128;

/// `value` as a YAML document.
#[must_use]
pub fn document(value: &Value) -> String {
    let mut out = "---".to_owned();
    if is_block(value) {
        out.push('\n');
        block(&mut out, value, 0);
    } else {
        out.push(' ');
        out.push_str(&scalar(value));
        out.push('\n');
    }
    out
}

/// Whether `value` takes lines of its own.
fn is_block(value: &Value) -> bool {
    match value {
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
        _ => false,
    }
}

/// Writes the lines of `value`, a list or an object with something in it, from the second one on after `indent`
/// spaces; the first starts where `out` ends.
fn block(out: &mut String, value: &Value, indent: usize) {
    let mut is_first = true;
    let mut start = |out: &mut String| {
        if !std::mem::take(&mut is_first) {
            out.extend(std::iter::repeat_n(' ', indent));
        }
    };
    match value {
        Value::Array(items) => {
            for item in items {
                start(out);
                out.push_str("- ");
                if is_block(item) {
                    block(out, item, indent + 2);
                } else {
                    out.push_str(&scalar(item));
                    out.push('\n');
                }
            }
        }
        Value::Object(fields) => {
            for (name, field) in fields {
                start(out);
                out.push_str(&key(name));
                if !is_block(field) {
                    out.push(' ');
                    out.push_str(&scalar(field));
                    out.push('\n');
                    continue;
                }
                let indent = if field.is_array() { indent } else { indent + 2 };
                out.push('\n');
                out.extend(std::iter::repeat_n(' ', indent));
                block(out, field, indent);
            }
        }
        _ => {}
    }
}

/// `name` and its colon, in quotes where a reader could take it for something else.
fn key(name: &str) -> String {
    let is_plain = name.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_')
        && name.len() <= LONGEST
        && name
            .chars()
            .all(|sign| sign.is_ascii_alphanumeric() || matches!(sign, '_' | '-' | '.' | '/'))
        && !WORDS.iter().any(|word| name.eq_ignore_ascii_case(word));
    match (is_plain, name.len() <= LONGEST) {
        (true, _) => format!("{name}:"),
        (false, true) => format!("{}:", quoted(name)),
        // YAML allows a longer name only behind a question mark.
        (false, false) => format!("? {}\n:", quoted(name)),
    }
}

/// `value` on one line.
fn scalar(value: &Value) -> String {
    match value {
        Value::String(text) => quoted(text),
        Value::Number(number) => {
            let text = number.to_string();
            match text.split_once('e') {
                // Without a point, YAML 1.1 takes it for a text.
                Some((digits, power)) if !digits.contains('.') => format!("{digits}.0E{power}"),
                Some((digits, power)) => format!("{digits}E{power}"),
                None => text,
            }
        }
        // `{}`, `[]`, `null`, `true` and `false` are the same in both.
        _ => value.to_string(),
    }
}

/// `text` in double quotes with JSON's escapes, and those of the signs that end a line in YAML.
fn quoted(text: &str) -> String {
    let json = Value::from(text).to_string();
    let mut out = String::with_capacity(json.len());
    for sign in json.chars() {
        if matches!(
            sign,
            '\u{7f}'..='\u{9f}' | '\u{2028}' | '\u{2029}' | '\u{feff}'
        ) {
            // Writing to a string cannot fail.
            let _ = write!(out, "\\u{:04x}", u32::from(sign));
        } else {
            out.push(sign);
        }
    }
    out
}

#[cfg(test)]
mod tests;
