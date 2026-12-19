//! Grok: named regular expressions (`%{IP:client}`) expanded from a bank of patterns, as OpenSearch's `Grok` expands
//! them, and matched with the semantics of its Oniguruma (Ruby) syntax: `^` and `$` match at line breaks, `(?m)` lets
//! `.` match one, and `\h` is a hexadecimal digit. The built-in bank is OpenSearch 3.10.1's, in `grok/patterns`.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/grok/>

mod translate;

use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock},
};

use fancy_regex::Regex;
use serde_json::{Number, Value};

use super::java;
use crate::error::IndexError;

/// The files of the built-in bank, in the order OpenSearch loads them: a later file replaces a name an earlier one
/// defines.
const FILES: [&str; 20] = [
    include_str!("grok/patterns/aws"),
    include_str!("grok/patterns/bacula"),
    include_str!("grok/patterns/bind"),
    include_str!("grok/patterns/bro"),
    include_str!("grok/patterns/exim"),
    include_str!("grok/patterns/firewalls"),
    include_str!("grok/patterns/grok-patterns"),
    include_str!("grok/patterns/haproxy"),
    include_str!("grok/patterns/java"),
    include_str!("grok/patterns/junos"),
    include_str!("grok/patterns/linux-syslog"),
    include_str!("grok/patterns/maven"),
    include_str!("grok/patterns/mcollective-patterns"),
    include_str!("grok/patterns/mongodb"),
    include_str!("grok/patterns/nagios"),
    include_str!("grok/patterns/postgresql"),
    include_str!("grok/patterns/rails"),
    include_str!("grok/patterns/redis"),
    include_str!("grok/patterns/ruby"),
    include_str!("grok/patterns/squid"),
];

static BUILTIN: LazyLock<Arc<BTreeMap<String, String>>> = LazyLock::new(|| {
    let mut bank = BTreeMap::new();
    for file in FILES {
        for line in file.lines() {
            let line = line.trim_start();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((name, pattern)) = line.split_once(char::is_whitespace) {
                bank.insert(name.to_owned(), pattern.trim_start().to_owned());
            }
        }
    }
    Arc::new(bank)
});

/// `%{NAME}`, `%{NAME:field}`, `%{NAME:field:type}` and `%{NAME:field=definition}`, as OpenSearch reads them.
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"%\{(?<name>(?<pattern>[A-z0-9]+)(?::(?<subname>[[:alnum:]@\[\]_:.-]+))?)(?:=(?<definition>(?:[^{}]+|\.+)+))?\}",
    )
    .unwrap_or_else(|_| unreachable!("the reference pattern compiles"))
});

/// The built-in patterns, by name.
#[must_use]
pub fn builtin() -> Arc<BTreeMap<String, String>> {
    Arc::clone(&BUILTIN)
}

/// A compiled grok expression.
#[derive(Debug)]
pub struct Grok {
    regex: Regex,
    captures: Vec<Capture>,
}

/// One named capture: its group name, the regex groups that carry it (the first that matched wins), and where it
/// goes.
#[derive(Debug)]
struct Capture {
    name: String,
    groups: Vec<String>,
    field: String,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    String,
    Int,
    Long,
    Float,
    Double,
    Boolean,
}

impl Grok {
    /// Compiles `pattern` with `bank`.
    ///
    /// # Errors
    ///
    /// OpenSearch's reason when the bank has a circular reference, a name is missing, or the expression does not
    /// compile.
    pub fn new(
        pattern: &str,
        bank: &BTreeMap<String, String>,
        custom: bool,
    ) -> Result<Self, String> {
        if custom {
            forbid_circular_references(bank)?;
        }
        let expanded = to_regex(pattern, bank)?;
        let translated = translate::translate(&expanded);
        let regex =
            Regex::new(&format!("(?m){}", translated.regex)).map_err(|error| error.to_string())?;
        let mut captures: Vec<Capture> = Vec::new();
        for (group, name) in translated.names {
            if let Some(capture) = captures.iter_mut().find(|capture| capture.name == name) {
                capture.groups.push(group);
                continue;
            }
            captures.push(Capture::new(group, &name));
        }
        Ok(Self { regex, captures })
    }

    /// The fields the first match in `text` captures, in order; a field captured twice gets a list. `None` when
    /// nothing matches.
    ///
    /// # Errors
    ///
    /// Java's `NumberFormatException` for a capture that does not convert to its type.
    pub fn captures(&self, text: &str) -> Result<Option<Vec<(String, Value)>>, IndexError> {
        let found = self
            .regex
            .captures(text)
            .map_err(|error| IndexError::illegal_argument(error.to_string()))?;
        let Some(found) = found else {
            return Ok(None);
        };
        let mut fields: Vec<(String, Value)> = Vec::new();
        for capture in &self.captures {
            let Some(matched) = capture.groups.iter().find_map(|group| found.name(group)) else {
                continue;
            };
            let value = convert(matched.as_str(), capture.kind)?;
            match fields.iter_mut().find(|(field, _)| *field == capture.field) {
                Some((_, Value::Array(list))) => list.push(value),
                Some((_, existing)) => *existing = Value::Array(vec![existing.take(), value]),
                None => fields.push((capture.field.clone(), value)),
            }
        }
        Ok(Some(fields))
    }
}

impl Capture {
    /// A capture from the regex group `group` named `name`: `PATTERN:field:type`, `PATTERN:field` or `field`.
    fn new(group: String, name: &str) -> Self {
        let parts = java_split(name);
        let field = (*parts.get(1).unwrap_or(&parts[0])).to_owned();
        let kind = match (parts.len(), parts.get(2).copied()) {
            (3, Some("int")) => Kind::Int,
            (3, Some("long")) => Kind::Long,
            (3, Some("float")) => Kind::Float,
            (3, Some("double")) => Kind::Double,
            (3, Some("boolean")) => Kind::Boolean,
            _ => Kind::String,
        };
        Self {
            name: name.to_owned(),
            groups: vec![group],
            field,
            kind,
        }
    }
}

/// `name` split on `:` as Java's `String.split` splits it: trailing empty parts are dropped.
fn java_split(name: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = name.split(':').collect();
    while parts.len() > 1 && parts.last() == Some(&"") {
        parts.pop();
    }
    parts
}

/// `text` as a value of `kind`, as Java's `parseInt`, `parseFloat` and the like read it.
fn convert(text: &str, kind: Kind) -> Result<Value, IndexError> {
    let integer = |bits: u32| -> Result<i64, IndexError> {
        let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(IndexError::number_format(text));
        }
        text.parse::<i64>()
            .ok()
            .filter(|value| bits == 64 || i32::try_from(*value).is_ok())
            .ok_or_else(|| IndexError::number_format(text))
    };
    Ok(match kind {
        Kind::String => Value::String(text.to_owned()),
        Kind::Int => Value::from(integer(32)?),
        Kind::Long => Value::from(integer(64)?),
        Kind::Float => {
            let float = java::parse_float(text)?;
            let shortest: f64 = float.to_string().parse().unwrap_or(f64::NAN);
            Number::from_f64(shortest).map_or(Value::Null, Value::Number)
        }
        Kind::Double => {
            Number::from_f64(java::parse_double(text)?).map_or(Value::Null, Value::Number)
        }
        Kind::Boolean => Value::Bool(text.eq_ignore_ascii_case("true")),
    })
}

/// `pattern` with every reference replaced by the pattern it names, as OpenSearch's `Grok.toRegex` does: a reference
/// with a field becomes a named group, one without a non-capturing group.
fn to_regex(pattern: &str, bank: &BTreeMap<String, String>) -> Result<String, String> {
    let mut done = String::new();
    let mut rest = pattern.to_owned();
    for _ in 0..100_000 {
        let found = REFERENCE
            .captures(&rest)
            .map_err(|error| error.to_string())?;
        let Some(found) = found else {
            done.push_str(&rest);
            return Ok(done);
        };
        let whole = found.get(0).map_or(0..0, |whole| whole.range());
        let name = found.name("pattern").map_or("", |name| name.as_str());
        let named = found.name("name").map_or("", |name| name.as_str());
        let definition = bank.get(name).ok_or_else(|| {
            format!("Unable to find pattern [{name}] in Grok's pattern dictionary")
        })?;
        if references_itself(definition, name) {
            return Err(format!("circular reference in pattern back [{name}]"));
        }
        let part = if found.name("subname").is_some() {
            format!("(?<{named}>{definition})")
        } else {
            format!("(?:{definition})")
        };
        done.push_str(&rest[..whole.start]);
        rest = format!("{part}{}", &rest[whole.end..]);
    }
    Err("Can not convert grok patterns to regular expression".to_owned())
}

fn references_itself(pattern: &str, name: &str) -> bool {
    pattern.contains(&format!("%{{{name}}}")) || pattern.contains(&format!("%{{{name}:"))
}

/// OpenSearch's check of a bank for patterns that reference themselves, directly or through others.
fn forbid_circular_references(bank: &BTreeMap<String, String>) -> Result<(), String> {
    for (name, pattern) in bank {
        if references_itself(pattern, name) {
            return Err(format!("circular reference in pattern [{name}][{pattern}]"));
        }
    }
    for (name, pattern) in bank {
        inner_forbid(bank, name, &mut Vec::new(), pattern, 0)?;
    }
    Ok(())
}

fn inner_forbid(
    bank: &BTreeMap<String, String>,
    name: &str,
    path: &mut Vec<String>,
    pattern: &str,
    depth: usize,
) -> Result<(), String> {
    if references_itself(pattern, name) {
        let message = match path.pop() {
            None => format!("circular reference in pattern [{name}][{pattern}]"),
            Some(last) if path.is_empty() => {
                format!(
                    "circular reference in pattern [{last}][{pattern}] back to pattern [{name}]"
                )
            }
            Some(last) => format!(
                "circular reference in pattern [{last}][{pattern}] back to pattern [{name}] via patterns [{}]",
                path.join("=>")
            ),
        };
        return Err(message);
    }
    if depth > 1000 {
        return Err(format!("circular reference in pattern [{name}][{pattern}]"));
    }
    let mut at = 0;
    while let Some(found) = pattern[at..].find("%{") {
        let begin = at + found + 2;
        let tail = &pattern[begin..];
        let Some(end) = tail.find(['}', ':']) else {
            return Err(format!(
                "pattern [{pattern}] has circular references to other pattern definitions"
            ));
        };
        let other = &tail[..end];
        path.push(other.to_owned());
        if let Some(next) = bank.get(other) {
            inner_forbid(bank, name, path, next, depth + 1)?;
        }
        at = begin;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
