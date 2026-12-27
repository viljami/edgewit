//! The patterns of `grok` (ADR 0408). The plugin has a library and patterns of its own, which differ from those of the ingest
//! processor: a reference without a name, such as `%{WORD}`, gives a field called as its pattern, also inside other patterns.
//! The patterns are those of Logstash 1.4 as OpenSearch's SQL plugin ships them, both under the Apache License 2.0.

use std::{collections::BTreeMap, sync::LazyLock};

use fancy_regex::Regex;

use crate::{java_regex::JavaRegex, ppl::illegal, sql::SqlError};

/// The name of parts that no field is wanted of.
const UNWANTED: &str = "UNWANTED";

/// How many references a pattern may come to.
const MOST: usize = 1000;

/// How long a pattern may come to be, with those it refers to in their places.
const LONGEST: usize = 1 << 20;

static PATTERNS: LazyLock<BTreeMap<&str, &str>> = LazyLock::new(|| {
    include_str!("grok/patterns")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once(' '))
        .map(|(name, pattern)| (name, pattern.trim()))
        .collect()
});

/// `%{NAME}`, `%{NAME:field}` and `%{NAME:field=definition}`.
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"%\{(?<name>(?<pattern>[a-zA-Z0-9_]+)(?::(?<field>[a-zA-Z0-9_:;,\-/\s.']+))?)(?:=(?<definition>[^{}]+))?\}",
    )
    .unwrap_or_else(|_| unreachable!("the reference pattern compiles"))
});

/// A compiled pattern.
#[derive(Debug)]
pub struct Grok {
    regex: JavaRegex,
    /// The fields, each with the group that has its value.
    fields: Vec<(String, String)>,
}

impl Grok {
    /// Reads `pattern`.
    pub fn read(pattern: &str) -> Result<Self, SqlError> {
        if pattern.trim().is_empty() {
            return Err(illegal("{pattern} should not be empty or null"));
        }
        let mut given: BTreeMap<String, String> = BTreeMap::new();
        let mut left = pattern.to_owned();
        let mut done = String::new();
        let mut fields: Vec<(String, String)> = Vec::new();
        for at in 0.. {
            let Some(found) = REFERENCE.captures(&left).ok().flatten() else {
                break;
            };
            if at == MOST || left.len() + done.len() > LONGEST {
                return Err(illegal(format!(
                    "Deep recursion pattern compilation of {pattern}"
                )));
            }
            let part = |name: &str| found.name(name).map(|part| part.as_str().to_owned());
            let whole = found.get(0).map_or(0..0, |whole| whole.range());
            let name = part("pattern").unwrap_or_default();
            if let Some(definition) = part("definition") {
                given.insert(name.clone(), definition);
            }
            let definition = given.get(&name).map(String::as_str);
            let definition = definition
                .or_else(|| PATTERNS.get(name.as_str()).copied())
                .ok_or_else(|| {
                    illegal(format!("No definition for key '{name}' found, aborting"))
                })?;
            let group = format!("name{at}");
            done.push_str(&left[..whole.start]);
            let rest = format!("(?<{group}>{definition}){}", &left[whole.end..]);
            let field = part("field").unwrap_or(name);
            left = rest;
            if field != UNWANTED && fields.iter().all(|(known, _)| *known != field) {
                fields.push((field, group));
            }
        }
        done.push_str(&left);
        let regex = JavaRegex::new(&done, "").map_err(super::unread)?;
        Ok(Self { regex, fields })
    }

    /// The names of the fields.
    pub fn names(&self) -> Vec<String> {
        self.fields.iter().map(|(field, _)| field.clone()).collect()
    }

    /// The fields' values at the first place in `text` that the pattern matches, empty where it does not.
    pub fn values(&self, text: &str) -> Vec<String> {
        let place = self.regex.captures(text).next();
        self.fields
            .iter()
            .map(|(_, group)| {
                let part = place.as_ref().and_then(|place| place.name(group));
                part.map_or_else(String::new, |part| part.as_str().to_owned())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
