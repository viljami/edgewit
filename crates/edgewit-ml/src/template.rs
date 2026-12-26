//! Filling in the placeholders of a connector: `${parameters.name}`, with a default as `${parameters.name:-default}`,
//! and `${credential.name}`.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::Refusal;

type Texts = BTreeMap<String, String>;

/// The most bytes that filled text may have: values may hold placeholders themselves, and so could grow without end.
const MAX_BYTES: usize = 100 * 1024 * 1024;

/// `text` with each `${<prefix>.name}` replaced by the value of that name, or by its default. One without either stays
/// as it is.
///
/// # Errors
///
/// A value holds a placeholder that leads back to itself, or the text becomes too long.
pub fn fill(text: &str, prefix: &str, values: &Texts) -> Result<String, Refusal> {
    fill_from(text, &format!("${{{prefix}."), values)
}

/// `text` with each placeholder that begins with `start` and ends with `}` filled in as [`fill`] does.
///
/// # Errors
///
/// Those of [`fill`].
pub fn fill_from(text: &str, start: &str, values: &Texts) -> Result<String, Refusal> {
    let mut out = String::new();
    append(&mut out, text, start, values, &mut Vec::new())?;
    Ok(out)
}

fn append<'a>(
    out: &mut String,
    text: &'a str,
    start: &str,
    values: &'a Texts,
    within: &mut Vec<&'a str>,
) -> Result<(), Refusal> {
    let mut rest = text;
    while let Some(at) = rest.find(start) {
        out.push_str(&rest[..at]);
        let inside = &rest[at + start.len()..];
        let Some(end) = inside.find('}') else {
            rest = &rest[at..];
            break;
        };
        let whole = &rest[at..=at + start.len() + end];
        rest = &inside[end + 1..];
        let (name, default) = match inside[..end].split_once(":-") {
            Some((name, default)) => (name, Some(default)),
            None => (&inside[..end], None),
        };
        match values.get(name) {
            Some(_) if within.contains(&name) => {
                return Err(Refusal::bad(format!(
                    "Infinite loop in property interpolation of {name}"
                )));
            }
            Some(value) => {
                within.push(name);
                append(out, value, start, values, within)?;
                within.pop();
            }
            None => out.push_str(default.unwrap_or(whole)),
        }
        if out.len() > MAX_BYTES {
            return Err(Refusal::bad(format!(
                "The text of the request has more than {MAX_BYTES} bytes"
            )));
        }
    }
    out.push_str(rest);
    Ok(())
}

/// The body of a request: `template` filled with `values`, which has to be JSON, or a line of JSON after another.
///
/// # Errors
///
/// It is no JSON, or a value is missing.
pub fn body(template: &str, values: &Texts) -> Result<String, Refusal> {
    let filled = fill(&nulls(template, values), "parameters", values)?;
    let is_json = |text: &str| serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok();
    let mut lines = filled
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    if filled.trim().is_empty() || !(is_json(&filled) || lines.all(is_json)) {
        return Err(Refusal::bad(format!("Invalid payload: {filled}")));
    }
    let missing: Vec<&str> = filled
        .split("${parameters.")
        .skip(1)
        .filter_map(|rest| rest.split_once('}'))
        .map(|(name, _)| name)
        .collect();
    if missing.is_empty() {
        return Ok(filled);
    }
    Err(Refusal::bad(format!(
        "Some parameter placeholder not filled in payload: {}",
        missing.join(", ")
    )))
}

/// `template` with `null`, without quotes, for each `"${parameters.name:-null}"` that has no value.
fn nulls(template: &str, values: &Texts) -> String {
    let (start, end) = ("\"${parameters.", ":-null}\"");
    let mut out = String::new();
    let mut rest = template;
    while let Some(at) = rest.find(start) {
        let inside = &rest[at + start.len()..];
        let name = inside.split(['}', ':']).next().unwrap_or_default();
        let is_null = inside[name.len()..].starts_with(end) && !values.contains_key(name);
        out.push_str(&rest[..at]);
        if is_null {
            out.push_str("null");
            rest = &inside[name.len() + end.len()..];
        } else {
            out.push_str(start);
            rest = inside;
        }
    }
    out + rest
}

/// `value` as it stands between the quotes of a text in JSON, unless it is an object or a list in JSON itself.
#[must_use]
pub fn escaped(value: &str) -> String {
    if matches!(
        serde_json::from_str(value),
        Ok(Value::Object(_) | Value::Array(_))
    ) {
        return value.to_owned();
    }
    quoted(value)
}

/// `value` as it stands between the quotes of a text in JSON.
#[must_use]
pub fn quoted(value: &str) -> String {
    let quoted = Value::from(value).to_string();
    quoted[1..quoted.len() - 1].to_owned()
}

#[cfg(test)]
mod tests;
