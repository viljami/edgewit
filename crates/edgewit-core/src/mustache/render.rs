//! Writing a template with its values.

use std::{borrow::Cow, fmt::Write as _};

use serde_json::{Map, Value};

use super::{Escape, Limits, Node, at_line, lookup};
use crate::{
    error::{ErrorKind, IndexError},
    ingest::{
        java,
        mustache::{display, escape_json},
    },
    java_hash,
};

pub(super) fn render(
    nodes: &[Node],
    escape: Escape,
    model: &Value,
    limits: Limits,
) -> Result<String, IndexError> {
    let mut writer = Writer {
        escape,
        limits,
        scopes: vec![Cow::Borrowed(model)],
        parts: 0,
    };
    let mut out = String::new();
    writer.write(nodes, &mut out)?;
    Ok(out)
}

struct Writer<'a> {
    escape: Escape,
    limits: Limits,
    scopes: Vec<Cow<'a, Value>>,
    parts: u32,
}

impl Writer<'_> {
    fn write(&mut self, nodes: &[Node], out: &mut String) -> Result<(), IndexError> {
        for node in nodes {
            self.parts += 1;
            match node {
                Node::Text(text) => out.push_str(text),
                Node::Nothing => {}
                Node::Value { name, escape, line } => {
                    let found = self.find(name, *line).map_err(|cause| {
                        let reason = format!("Failed to get value for {name}");
                        IndexError::of(ErrorKind::MustacheException, at_line(&reason, *line))
                            .with_caused_by(cause)
                    })?;
                    let text = found.as_deref().map(display).unwrap_or_default();
                    match self.escape {
                        Escape::Json if *escape => escape_json(&text, out),
                        Escape::Url if *escape => encode(&text, out),
                        _ => out.push_str(&text),
                    }
                }
                Node::Section {
                    name,
                    inverted,
                    line,
                    nodes,
                } => {
                    let value = self.find(name, *line)?.filter(|value| is_something(value));
                    match value {
                        None if *inverted => self.write(nodes, out)?,
                        Some(value) if !inverted => self.each(value, nodes, out)?,
                        _ => {}
                    }
                }
                Node::Block(nodes) => self.write(nodes, out)?,
                Node::Json { name, line } => {
                    if let Some(value) = self.named(name.as_deref(), *line)? {
                        match value.as_ref() {
                            Value::Array(_) | Value::Object(_) => json(&value, out),
                            other => out.push_str(&display(other)),
                        }
                    }
                }
                Node::Join {
                    name,
                    delimiter,
                    line,
                    nodes,
                } => match self.named(name.as_deref(), *line)?.as_deref() {
                    Some(Value::Array(items)) => join(items, delimiter, *line, out)?,
                    _ => self.write(nodes, out)?,
                },
                Node::Url(nodes) => {
                    let mut inner = String::new();
                    self.write(nodes, &mut inner)?;
                    encode(&inner, out);
                }
            }
            let Limits { parts, bytes } = self.limits;
            if self.parts > parts || out.len() > bytes {
                return Err(IndexError::illegal_argument(format!(
                    "the template writes more than {parts} parts or {bytes} bytes"
                )));
            }
        }
        Ok(())
    }
}

impl<'a> Writer<'a> {
    fn find(&self, name: &str, line: u32) -> Result<Option<Cow<'a, Value>>, IndexError> {
        lookup::find(&self.scopes, name).map_err(|cause| {
            IndexError::of(ErrorKind::MustacheException, at_line(&cause.reason, line))
                .with_caused_by(cause)
        })
    }

    fn named(&self, name: Option<&str>, line: u32) -> Result<Option<Cow<'a, Value>>, IndexError> {
        name.map_or(Ok(None), |name| self.find(name, line))
    }

    /// Writes `nodes` for each entry of a list, or once for another value. An entry that is `null` leaves the scope as it is.
    fn each(
        &mut self,
        value: Cow<'a, Value>,
        nodes: &[Node],
        out: &mut String,
    ) -> Result<(), IndexError> {
        if let Cow::Borrowed(Value::Array(items)) = value {
            for item in items {
                if item.is_null() {
                    self.write(nodes, out)?;
                } else {
                    self.within(Cow::Borrowed(item), nodes, out)?;
                }
            }
            return Ok(());
        }
        self.within(value, nodes, out)
    }

    fn within(
        &mut self,
        scope: Cow<'a, Value>,
        nodes: &[Node],
        out: &mut String,
    ) -> Result<(), IndexError> {
        self.scopes.push(scope);
        self.write(nodes, out)?;
        self.scopes.pop();
        Ok(())
    }
}

/// Whether a section opens for `value`. Zero and an empty object open it.
fn is_something(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        _ => true,
    }
}

fn join(items: &[Value], delimiter: &str, line: u32, out: &mut String) -> Result<(), IndexError> {
    for (at, item) in items.iter().enumerate() {
        if item.is_null() {
            let cause = IndexError::of(
                ErrorKind::NullPointerException,
                "Cannot invoke \"Object.toString()\" because \"object\" is null",
            );
            return Err(IndexError::of(
                ErrorKind::MustacheException,
                at_line("Function failure", line),
            )
            .with_caused_by(cause));
        }
        if at > 0 {
            out.push_str(delimiter);
        }
        out.push_str(&java::to_string(item));
    }
    Ok(())
}

/// Writes `value` as OpenSearch writes JSON: doubles as Java prints them, and an object's keys in the order of a `HashMap`.
fn json(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(_) | Value::Number(_) => out.push_str(&java::to_string(value)),
        Value::String(text) => quote(text, out),
        Value::Array(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                json(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => object(map, out),
    }
}

fn object(map: &Map<String, Value>, out: &mut String) {
    out.push('{');
    for (at, (key, value)) in java_hash::entries(map).into_iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        quote(key, out);
        out.push(':');
        json(value, out);
    }
    out.push('}');
}

fn quote(text: &str, out: &mut String) {
    out.push('"');
    escape_json(text, out);
    out.push('"');
}

/// `URLEncoder.encode(text, "UTF-8")`.
fn encode(text: &str, out: &mut String) {
    for byte in text.bytes() {
        match byte {
            b' ' => out.push('+'),
            b'.' | b'-' | b'*' | b'_' => out.push(char::from(byte)),
            _ if byte.is_ascii_alphanumeric() => out.push(char::from(byte)),
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
}
