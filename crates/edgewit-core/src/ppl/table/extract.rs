//! The commands that read texts with patterns (ADR 0408): `regex`, `parse`, `grok`, `rex` and `replace`.

use serde_json::Value;

use super::{Table, beside::sql_name};
use crate::{
    analysis::budget::Budget,
    error::IndexError,
    java_regex::JavaRegex,
    mapping::FieldType,
    ppl::{command::Rex, illegal, refused},
    sql::{
        SqlError,
        expression::{Context, Dialect, Expr},
        kind::Kind,
        memory::{self, Kept},
        rows::first,
    },
};
use grok::Grok;
use sed::{Sed, Swap};

mod grok;
mod sed;

/// The fields that a pattern gives, with their values in a text.
type Found = Vec<Value>;

/// An expression that does not compile.
fn unread(error: IndexError) -> SqlError {
    refused("PatternSyntaxException", error.reason)
}

impl Table {
    /// The rows in whose `field` the pattern finds something, or without `is_kept` nothing; rows without a value go.
    pub(super) fn matching(
        mut self,
        field: &str,
        pattern: &str,
        is_kept: bool,
    ) -> Result<Self, SqlError> {
        self.text_of("Regex", field)?;
        let regex = JavaRegex::new(pattern, "").map_err(unread)?;
        self.rows.retain(|row| {
            row.get(field)
                .and_then(|value| first(value).as_str())
                .is_some_and(|text| regex.matches(text) == is_kept)
        });
        Ok(self)
    }

    /// The groups of a pattern that the whole text of `source` matches, or of the first place that a grok pattern matches: an
    /// empty text where it does not.
    pub(super) fn parsed(
        self,
        source: &Expr,
        pattern: &str,
        is_grok: bool,
    ) -> Result<Self, SqlError> {
        let bound = self.bound(source)?;
        if !bound.kind.is_string() {
            let function = if is_grok {
                "INTERNAL_GROK"
            } else {
                "INTERNAL_PARSE"
            };
            return Err(refused(
                "ExpressionEvaluationException",
                format!(
                    "{function} function expects {{[STRING,STRING,STRING]}}, but got [{},STRING,STRING]",
                    bound.kind.core()
                ),
            ));
        }
        let context = Context::new(Dialect::Ppl);
        let read = |row: &serde_json::Map<String, Value>| {
            bound.evaluate(&context, &|name| row.get(name).cloned().unwrap_or_default())
        };
        let texts = self
            .rows
            .iter()
            .map(read)
            .collect::<Result<Vec<_>, SqlError>>()?;
        if is_grok {
            let grok = Grok::read(pattern)?;
            let names = grok.names();
            let found = each(&texts, "grok", |text| {
                let values = grok.values(text.as_str().unwrap_or_default());
                values.into_iter().map(Value::from).collect()
            })?;
            return Ok(self.with(names, &FieldType::Keyword.into(), found));
        }
        let names = groups(pattern)?;
        if names.is_empty() {
            return Ok(self);
        }
        let regex = JavaRegex::whole(pattern).map_err(unread)?;
        let found = each(&texts, "parse", |text| {
            let found = regex.captures(text.as_str().unwrap_or_default()).next();
            let found = found.filter(|_| text.is_string());
            let group = |name: &String| {
                let group = found.as_ref().and_then(|found| found.name(name));
                group.map_or("", |group| group.as_str()).into()
            };
            names.iter().map(group).collect()
        })?;
        Ok(self.with(names, &FieldType::Keyword.into(), found))
    }

    /// What the groups of a pattern find in a text, or the text as `sed` changes it.
    pub(super) fn rex(self, rex: &Rex) -> Result<Self, SqlError> {
        let kind = self.field(&rex.field)?.kind;
        let is_text = kind.is_string();
        let texts: Vec<Option<String>> = self
            .rows
            .iter()
            .map(|row| Some(first(row.get(&rex.field)?).as_str()?.to_owned()))
            .collect();
        if rex.is_sed {
            let sed = Sed::read(&rex.pattern)?;
            self.text_of("Rex", &rex.field)?;
            let changed = each(&texts, "rex", |text| {
                let changed = |text| sed.apply(text, &mut Budget::default());
                vec![text.as_deref().map(changed).into()]
            })?;
            return Ok(self.with(vec![rex.field.clone()], &kind, changed));
        }
        let names = groups(&rex.pattern)?;
        if names.is_empty() {
            return Err(illegal(
                "Rex pattern must contain at least one named capture group",
            ));
        }
        if !is_text {
            return Err(refused(
                "ExpressionEvaluationException",
                format!(
                    "REX_EXTRACT function expects {{[STRING,STRING,INTEGER]|[STRING,STRING,STRING]}}, but got \
                     [{},STRING,STRING]",
                    kind.core()
                ),
            ));
        }
        let regex = JavaRegex::new(&rex.pattern, "").map_err(unread)?;
        let mut found = each(&texts, "rex", |text| match text {
            Some(text) => extracted(&regex, &names, rex, text),
            None => vec![Value::Null; names.len() + 1],
        })?;
        let kind: Kind = if rex.most > 1 {
            Kind::list(FieldType::Keyword)
        } else {
            FieldType::Keyword.into()
        };
        let Some(offsets) = &rex.offsets else {
            return Ok(self.with(names, &kind, found));
        };
        let offset = found
            .iter_mut()
            .filter_map(Vec::pop)
            .map(|value| vec![value]);
        let offset = offset.collect();
        Ok(self.with(names, &kind, found).with(
            vec![offsets.clone()],
            &FieldType::Keyword.into(),
            offset,
        ))
    }

    /// Each text of `fields` with every pair's first text replaced by its second: `*` stands for any part, and then the whole
    /// text has to match.
    pub(super) fn replaced(
        mut self,
        pairs: &[(String, String)],
        fields: &[String],
    ) -> Result<Self, SqlError> {
        for field in fields {
            self.text_of("Replace", field)?;
        }
        let pairs = pairs
            .iter()
            .map(|(from, to)| Swap::new(from, to))
            .collect::<Result<Vec<_>, _>>()?;
        let mut kept = Kept::default();
        for row in &mut self.rows {
            memory::check(Dialect::Ppl)?;
            for field in fields {
                if let Some(Value::String(text)) = row.get_mut(field) {
                    for pair in &pairs {
                        *text = pair.apply(text, &mut Budget::default());
                    }
                    kept.grew(text.len(), "replace", Dialect::Ppl)?;
                }
            }
        }
        Ok(self)
    }

    /// Checks that `field` holds texts, for `command`.
    fn text_of(&self, command: &str, field: &str) -> Result<(), SqlError> {
        let kind = self.field(field)?.kind;
        if kind.is_string() || kind.is_temporal() {
            return Ok(());
        }
        let kind = sql_name(&kind, "VARCHAR");
        Err(illegal(format!(
            "{command} command requires field of string type, but got {kind} for field '{field}'"
        )))
    }

    /// The table with the columns `names` of the type `kind`, whose values each row of `found` has; they come last, also where
    /// they were there before.
    fn with(mut self, names: Vec<String>, kind: &Kind, found: Vec<Found>) -> Self {
        let mut values = found.into_iter();
        for row in &mut self.rows {
            row.extend(names.iter().cloned().zip(values.next().unwrap_or_default()));
        }
        for name in names {
            self.set(&name, kind.clone());
        }
        self
    }
}

/// What `find` finds in each of `texts` for `command`, counted towards the memory of all searches.
fn each<T>(texts: &[T], command: &str, find: impl Fn(&T) -> Found) -> Result<Vec<Found>, SqlError> {
    let mut kept = Kept::default();
    texts
        .iter()
        .map(|text| {
            memory::check(Dialect::Ppl)?;
            let found = [find(text)];
            kept.grew(memory::size_sent(&found), command, Dialect::Ppl)?;
            let [found] = found;
            Ok(found)
        })
        .collect()
}

/// The names of the groups in `pattern`, in order.
fn groups(pattern: &str) -> Result<Vec<String>, SqlError> {
    let mut names = Vec::new();
    for part in pattern.split("(?<").skip(1) {
        let Some((name, _)) = part.split_once('>') else {
            continue;
        };
        if name.starts_with(['=', '!']) {
            continue;
        }
        let is_name = name.starts_with(|first: char| first.is_ascii_alphabetic())
            && name.chars().all(|c| c.is_ascii_alphanumeric());
        if !is_name {
            return Err(illegal(format!("Invalid capture group name '{name}'.")));
        }
        if names.iter().any(|taken| taken == name) {
            return Err(refused(
                "PatternSyntaxException",
                format!("Named capturing group <{name}> is already defined"),
            ));
        }
        names.push(name.to_owned());
    }
    Ok(names)
}

/// What the groups `names` find in `text`, at up to `rex.most` places, and at last where the first place has them.
fn extracted(regex: &JavaRegex, names: &[String], rex: &Rex, text: &str) -> Found {
    let places: Vec<_> = regex.captures(text).take(rex.most.max(1)).collect();
    let part = |place: &fancy_regex::Captures<'_, str>, name: &String| {
        Some(Value::from(place.name(name)?.as_str()))
    };
    let mut found: Found = names
        .iter()
        .map(|name| {
            if rex.most < 2 {
                return places
                    .first()
                    .and_then(|place| part(place, name))
                    .unwrap_or_default();
            }
            let parts: Vec<Value> = places.iter().map_while(|place| part(place, name)).collect();
            if parts.is_empty() {
                Value::Null
            } else {
                parts.into()
            }
        })
        .collect();
    if rex.offsets.is_some() {
        found.push(offsets(names, places.first(), text));
    }
    found
}

/// Where each group is in `text`, as `a=0-2&b=4-4`, counted in Java's characters. As in OpenSearch, the first name stands
/// for the first group, also where that has none.
fn offsets(names: &[String], place: Option<&fancy_regex::Captures<'_, str>>, text: &str) -> Value {
    let Some(place) = place else {
        return Value::Null;
    };
    let units = |end: usize| text[..end].encode_utf16().count();
    let mut found: Vec<String> = names
        .iter()
        .enumerate()
        .filter_map(|(at, name)| {
            let group = place.get(at + 1)?;
            let (start, end) = (units(group.start()), units(group.end()));
            Some(if end == 0 {
                format!("{name}={start}--1")
            } else {
                format!("{name}={start}-{}", end - 1)
            })
        })
        .collect();
    found.sort();
    if found.is_empty() {
        Value::Null
    } else {
        found.join("&").into()
    }
}

#[cfg(test)]
mod tests;
