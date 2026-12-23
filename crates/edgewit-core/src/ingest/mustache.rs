//! Mustache templates in processor options, as OpenSearch renders them in pipelines: `{{field}}` writes a field of
//! the document with JSON string escaping, `{{{field}}}` and `{{& field}}` without, and `{{! comment}}` nothing. A
//! missing or `null` field writes nothing. Sections and partials are refused.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/set/>

use std::fmt::Write;

use serde_json::Value;

use super::{document::Document, java};
use crate::error::IndexError;

/// One piece of a template.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    Field { path: String, escape: bool },
}

/// A parsed template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    source: String,
    parts: Vec<Part>,
}

impl Template {
    /// Parses `source`.
    ///
    /// # Errors
    ///
    /// `parse_exception` for an unclosed tag, or a section or partial, which Edgewit does not support.
    pub fn parse(source: &str) -> Result<Self, IndexError> {
        let mut parts = Vec::new();
        let mut rest = source;
        while let Some(open) = rest.find("{{") {
            if open > 0 {
                parts.push(Part::Text(rest[..open].to_owned()));
            }
            let after = &rest[open + 2..];
            let (inner, escape, len) = if let Some(body) = after.strip_prefix('{') {
                let close = body.find("}}}").ok_or_else(|| unclosed(source))?;
                (&body[..close], false, close + 4)
            } else {
                let close = after.find("}}").ok_or_else(|| unclosed(source))?;
                (&after[..close], true, close + 2)
            };
            rest = &after[len..];
            let inner = inner.trim();
            match inner.chars().next() {
                Some('!') => {}
                Some('&') => parts.push(Part::Field {
                    path: inner[1..].trim().to_owned(),
                    escape: false,
                }),
                Some('#' | '^' | '/' | '>' | '<' | '$' | '=') => {
                    return Err(IndexError::parse(format!(
                        "the template [{source}] uses a mustache section or partial, which is not supported by Edgewit"
                    )));
                }
                _ => parts.push(Part::Field {
                    path: inner.to_owned(),
                    escape,
                }),
            }
        }
        if !rest.is_empty() {
            parts.push(Part::Text(rest.to_owned()));
        }
        Ok(Self {
            source: source.to_owned(),
            parts,
        })
    }

    /// Whether the template writes no field: it is plain text.
    #[must_use]
    pub fn is_plain(&self) -> bool {
        self.parts.iter().all(|part| matches!(part, Part::Text(_)))
    }

    /// The template as given.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The template with the fields of `doc` filled in.
    #[must_use]
    pub fn render(&self, doc: &Document) -> String {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Field { path, escape } => {
                    let text = lookup(doc, path).map(display).unwrap_or_default();
                    if *escape {
                        escape_json(&text, &mut out);
                    } else {
                        out.push_str(&text);
                    }
                }
            }
        }
        out
    }
}

/// The value `path` names in the template's model: the document's fields, `_source` and `_ingest`.
fn lookup<'a>(doc: &'a Document, path: &str) -> Option<&'a Value> {
    let path = path.strip_prefix("_source.").unwrap_or(path);
    let (root, path) = match path.strip_prefix("_ingest.") {
        Some(rest) => (doc.ingest(), rest),
        None => (doc.ctx(), path),
    };
    let mut keys = path.split('.');
    let mut current = root.get(keys.next()?)?;
    for key in keys {
        current = match current {
            Value::Object(map) => map.get(key)?,
            Value::Array(items) => items.get(key.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(current)
}

/// A value as a template writes it: a list as the map of its positions, as OpenSearch's template model holds it.
#[must_use]
pub fn display(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Array(items) => {
            let entries: Vec<String> = items
                .iter()
                .enumerate()
                .map(|(at, item)| format!("{at}={}", java::to_string(item)))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
        other => java::to_string(other),
    }
}

/// Writes `text` as the inside of a JSON string, as OpenSearch escapes template values.
pub fn escape_json(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ch if u32::from(ch) < 0x20 => {
                let _ = write!(out, "\\u{:04X}", u32::from(ch));
            }
            ch => out.push(ch),
        }
    }
}

fn unclosed(source: &str) -> IndexError {
    IndexError::parse(format!(
        "the template [{source}] has an unclosed mustache tag"
    ))
}

/// A processor's value option: a template wherever a string is, in maps and lists too.
#[derive(Debug, Clone, PartialEq)]
pub enum ValueSource {
    Text(Template),
    List(Vec<ValueSource>),
    Map(Vec<(String, ValueSource)>),
    Other(Value),
}

impl ValueSource {
    /// Parses `value`.
    ///
    /// # Errors
    ///
    /// Those of [`Template::parse`].
    pub fn parse(value: &Value) -> Result<Self, IndexError> {
        Ok(match value {
            Value::String(text) => Self::Text(Template::parse(text)?),
            Value::Array(items) => {
                Self::List(items.iter().map(Self::parse).collect::<Result<_, _>>()?)
            }
            Value::Object(map) => Self::Map(
                map.iter()
                    .map(|(key, value)| Ok((key.clone(), Self::parse(value)?)))
                    .collect::<Result<_, IndexError>>()?,
            ),
            other => Self::Other(other.clone()),
        })
    }

    /// The value with the fields of `doc` filled in.
    #[must_use]
    pub fn render(&self, doc: &Document) -> Value {
        match self {
            Self::Text(template) => Value::String(template.render(doc)),
            Self::List(items) => Value::Array(items.iter().map(|item| item.render(doc)).collect()),
            Self::Map(entries) => Value::Object(
                entries
                    .iter()
                    .map(|(key, value)| (key.clone(), value.render(doc)))
                    .collect(),
            ),
            Self::Other(value) => value.clone(),
        }
    }
}

#[cfg(test)]
mod tests;
