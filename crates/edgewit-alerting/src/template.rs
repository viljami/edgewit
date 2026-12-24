//! The mustache templates of messages and queries, as OpenSearch renders them: values are escaped as in a JSON string,
//! `{{{ }}}` and `{{& }}` write them as they are, lists and objects open sections, and `toJson` and `join` write a value
//! as JSON or its entries with commas.
//! <https://docs.opensearch.org/3.10/observing-your-data/alerting/actions/>

use edgewit_core::ingest::{
    java,
    mustache::{display, escape_json},
};
use serde_json::Value;

use crate::Refusal;

/// How many sections can be open at once.
const DEEPEST: usize = 50;

/// The longest text that a template writes, in bytes.
pub const LONGEST: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    pub source: String,
    parts: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq)]
enum Part {
    Text(String),
    Value {
        path: String,
        escape: bool,
    },
    Section {
        path: String,
        kind: Kind,
        parts: Vec<Part>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `{{#name}}`: once for each entry of a list, or once when there is something.
    Each,
    /// `{{^name}}`: when there is nothing.
    Without,
    /// `{{#toJson}}name{{/toJson}}`.
    Json,
    /// `{{#join}}name{{/join}}`.
    Join,
}

/// A section that is still open, with the parts before it.
struct Open {
    name: String,
    kind: Kind,
    before: Vec<Part>,
}

impl Template {
    /// # Errors
    ///
    /// A tag or a section is not closed, or it uses partials, other delimiters or `url`, which Edgewit does not have, or more than
    /// [`DEEPEST`] sections are open.
    pub fn parse(source: &str) -> Result<Self, Refusal> {
        let refused = |what: &str| Err(Refusal::bad(format!("{what} in the template [{source}]")));
        let mut parts = Vec::new();
        let mut open: Vec<Open> = Vec::new();
        let mut at = 0;
        while let Some(start) = source[at..].find("{{").map(|found| at + found) {
            let raw = source[start + 2..].starts_with('{');
            let (from, close) = if raw {
                (start + 3, "}}}")
            } else {
                (start + 2, "}}")
            };
            let Some(length) = source[from..].find(close) else {
                return refused("Unclosed tag");
            };
            let tag = source[from..from + length].trim();
            let end = from + length + close.len();
            let name = tag.get(1..).unwrap_or_default().trim().to_owned();
            let sign = tag.chars().next().filter(|_| !raw);
            let is_block = matches!(sign, Some('#' | '^' | '/' | '!'));
            let (text_end, next) = is_block
                .then(|| own_line(source, start, end))
                .flatten()
                .unwrap_or((start, end));
            if text_end > at {
                parts.push(Part::Text(source[at..text_end].to_owned()));
            }
            at = next;
            match sign {
                Some('!') => {}
                Some('#' | '^') => {
                    let kind = match name.as_str() {
                        "url" => return refused("[url] is not supported by Edgewit"),
                        _ if sign == Some('^') => Kind::Without,
                        "toJson" => Kind::Json,
                        "join" => Kind::Join,
                        _ => Kind::Each,
                    };
                    if open.len() == DEEPEST {
                        return refused(&format!("More than {DEEPEST} open sections"));
                    }
                    let before = std::mem::take(&mut parts);
                    open.push(Open { name, kind, before });
                }
                Some('/') => {
                    let Some(section) = open.pop().filter(|section| section.name == name) else {
                        return refused(&format!("Section [{name}] is closed but not open"));
                    };
                    let inner = std::mem::replace(&mut parts, section.before);
                    parts.push(closed(section.name, section.kind, inner));
                }
                Some('>' | '<' | '$' | '=') => {
                    return refused("Partials and delimiters are not supported by Edgewit");
                }
                Some('&') => parts.push(Part::Value {
                    path: name,
                    escape: false,
                }),
                _ => parts.push(Part::Value {
                    path: tag.to_owned(),
                    escape: !raw,
                }),
            }
        }
        if let Some(section) = open.pop() {
            return refused(&format!("Section [{}] is not closed", section.name));
        }
        if at < source.len() {
            parts.push(Part::Text(source[at..].to_owned()));
        }
        Ok(Self {
            source: source.to_owned(),
            parts,
        })
    }

    /// The template with the values of `model`. Sections over lists can make a short template write without an end, so
    /// it stops after `most` bytes; what writes nothing counts too.
    ///
    /// # Errors
    ///
    /// The text is longer.
    pub fn render(&self, model: &Value, most: usize) -> Result<String, String> {
        let mut out = Text {
            text: String::new(),
            left: most,
        };
        match write(&self.parts, &mut vec![model], &mut out) {
            Some(()) => Ok(out.text),
            None => Err(format!(
                "The text of a template is longer than {most} bytes"
            )),
        }
    }
}

/// A text, and how much longer it may get.
struct Text {
    text: String,
    left: usize,
}

impl Text {
    /// Adds `more`; `None` when that is too much.
    fn push(&mut self, more: &str) -> Option<()> {
        self.left = self.left.checked_sub(more.len().max(1))?;
        self.text.push_str(more);
        Some(())
    }
}

/// `toJson` and `join` have the name of their value inside; the others have parts.
fn closed(name: String, kind: Kind, parts: Vec<Part>) -> Part {
    let inside = match (kind, parts.as_slice()) {
        (Kind::Json | Kind::Join, [Part::Text(path)]) => Some(path.trim().to_owned()),
        _ => None,
    };
    match inside {
        Some(path) => Part::Section {
            path,
            kind,
            parts: Vec::new(),
        },
        None => Part::Section {
            path: name,
            kind,
            parts,
        },
    }
}

/// Where the text before a tag ends and the text after it begins, when the tag is alone on its line: the line goes.
fn own_line(source: &str, start: usize, end: usize) -> Option<(usize, usize)> {
    let is_blank = |c: char| c.is_whitespace() && c != '\n';
    let before = source[..start].trim_end_matches(is_blank);
    let after = source[end..].trim_start_matches(is_blank);
    let is_first = before.is_empty() || before.ends_with('\n');
    let next = source.len() - after.len();
    match after.strip_prefix('\n') {
        Some(_) if is_first => Some((before.len(), next + 1)),
        None if is_first && after.is_empty() => Some((before.len(), next)),
        _ => None,
    }
}

/// Writes `parts`; `None` when `out` is full.
fn write(parts: &[Part], scopes: &mut Vec<&Value>, out: &mut Text) -> Option<()> {
    for part in parts {
        match part {
            Part::Text(text) => out.push(text)?,
            Part::Value { path, escape } => {
                let text = find(scopes, path).map(display).unwrap_or_default();
                if *escape {
                    let mut escaped = String::new();
                    escape_json(&text, &mut escaped);
                    out.push(&escaped)?;
                } else {
                    out.push(&text)?;
                }
            }
            Part::Section { path, kind, parts } => {
                let value = find(scopes, path).filter(|value| is_something(value));
                match (kind, value) {
                    (Kind::Each, Some(Value::Array(entries))) => {
                        for entry in entries {
                            within(parts, entry, scopes, out)?;
                        }
                    }
                    (Kind::Each, Some(value)) => within(parts, value, scopes, out)?,
                    (Kind::Without, None) => write(parts, scopes, out)?,
                    (Kind::Json, Some(value)) => out.push(&value.to_string())?,
                    (Kind::Join, Some(Value::Array(entries))) => {
                        let texts: Vec<String> = entries.iter().map(java::to_string).collect();
                        out.push(&texts.join(","))?;
                    }
                    (Kind::Join, Some(value)) => out.push(&java::to_string(value))?,
                    _ => {}
                }
            }
        }
    }
    Some(())
}

/// Writes `parts` for `scope`, which counts by itself, because its parts may write nothing.
fn within<'a>(
    parts: &[Part],
    scope: &'a Value,
    scopes: &mut Vec<&'a Value>,
    out: &mut Text,
) -> Option<()> {
    out.push("")?;
    scopes.push(scope);
    write(parts, scopes, out)?;
    scopes.pop();
    Some(())
}

/// What `path` leads to from the innermost scope that has its first name; `.` is that scope itself.
fn find<'a>(scopes: &[&'a Value], path: &str) -> Option<&'a Value> {
    if path == "." {
        return scopes.last().copied();
    }
    let mut names = path.split('.');
    let first = names.next()?;
    let start = scopes.iter().rev().find_map(|scope| step(scope, first))?;
    names.try_fold(start, step)
}

fn step<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    match value {
        Value::Array(entries) => entries.get(name.parse::<usize>().ok()?),
        _ => value.get(name),
    }
}

/// Whether a section opens for `value`.
fn is_something(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::String(text) => !text.is_empty(),
        Value::Array(entries) => !entries.is_empty(),
        _ => true,
    }
}

#[cfg(test)]
mod tests;
