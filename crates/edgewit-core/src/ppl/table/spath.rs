//! `spath` without a path (ADR 0416): every value in a JSON text by its path, as OpenSearch's plugin writes the paths:
//! `a.b`, and `a{}.b` below a list. What the commands after it name below that object is read out of it then.

use std::{cell::RefCell, fmt};

use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use super::{Table, column};
use crate::{
    aggs::render::java_double,
    breaker,
    mapping::{FieldType, Properties},
    ppl::{command::Command, refused},
    sql::{
        SqlError,
        expression::Dialect,
        memory::{self, Kept},
    },
};

/// The values found so far, each path's as they came.
type Found = Vec<(String, Vec<String>)>;

/// How many paths of a text are kept; more are passed over.
const MOST: usize = 10_000;

impl Table {
    pub(super) fn spath(mut self, input: &str, output: &str) -> Result<Self, SqlError> {
        let kind = self.field(input)?.kind;
        if !matches!(kind.core(), "STRING" | "UNDEFINED") {
            return Err(refused(
                "ExpressionEvaluationException",
                format!(
                    "JSON_EXTRACT_ALL function expects {{[STRING]}}, but got [{}]",
                    kind.core()
                ),
            ));
        }
        let mut kept = Kept::default();
        for row in &mut self.rows {
            memory::check(Dialect::Ppl)?;
            let text = match row.get(input) {
                Some(Value::Array(values)) => values.first(),
                value => value,
            };
            let value = text
                .and_then(Value::as_str)
                .and_then(extracted)
                .map_or(Value::Null, Value::Object);
            kept.grew(breaker::size_of(&value), "spath", Dialect::Ppl)?;
            row.insert(output.to_owned(), value);
        }
        let below = format!("{output}.");
        let shown = &self.columns;
        self.available.retain(|field| {
            !field.name.starts_with(&below) || shown.iter().any(|shown| shown.name == field.name)
        });
        self.set(output, FieldType::Object(Properties::default()));
        self.extracted.push(output.to_owned());
        Ok(self)
    }

    /// Makes the values that `command` names below an object of `spath` fields of their own, which are not shown.
    pub(super) fn read_below(&mut self, command: &Command) {
        if self.extracted.is_empty() {
            return;
        }
        let named = RefCell::new(Vec::new());
        let _ = command.clone().known(&|name| {
            named.borrow_mut().push(name.to_owned());
            None
        });
        for name in named.into_inner() {
            let own = |object: &&String| {
                let path = name.strip_prefix(object.as_str());
                path.is_some_and(|path| path.starts_with('.'))
            };
            let Some(object) = self.extracted.iter().find(own).cloned() else {
                continue;
            };
            if self.has(&name) || !self.has(&object) {
                continue;
            }
            let path = &name[object.len() + 1..];
            for row in &mut self.rows {
                let value = row.get(&object).and_then(|object| object.get(path));
                let value = value.cloned().unwrap_or_default();
                row.insert(name.clone(), value);
            }
            self.available
                .push(column(name.clone(), FieldType::Keyword));
        }
    }
}

/// The values of `text` by their paths, those of one path as a list in a text. A text that breaks off gives those before,
/// and one that is a value alone none.
fn extracted(text: &str) -> Option<Map<String, Value>> {
    if text.trim().is_empty() {
        return None;
    }
    let mut found = Found::new();
    let mut is_value = false;
    let seed = Below {
        path: "",
        found: &mut found,
        is_value: &mut is_value,
    };
    let mut deserializer = serde_json::Deserializer::from_str(text);
    // What is wrong with the text is not told.
    let _ = seed.deserialize(&mut deserializer);
    if is_value {
        return None;
    }
    let shown = found.into_iter().map(|(path, mut values)| {
        let text = match values.len() {
            1 => values.remove(0),
            _ => format!("[{}]", values.join(", ")),
        };
        (path, Value::from(text))
    });
    Some(shown.collect())
}

/// Reads one JSON value at `path`.
struct Below<'a> {
    path: &'a str,
    found: &'a mut Found,
    /// Whether the whole text is a value that is neither an object nor a list.
    is_value: &'a mut bool,
}

impl Below<'_> {
    fn add(self, value: String) {
        if self.path.is_empty() {
            *self.is_value = true;
        } else if let Some((_, values)) = self.found.iter_mut().find(|(path, _)| path == self.path)
        {
            values.push(value);
        } else if self.found.len() < MOST {
            self.found.push((self.path.to_owned(), vec![value]));
        }
    }
}

impl<'de> DeserializeSeed<'de> for Below<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Below<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_unit<E: Error>(self) -> Result<(), E> {
        self.add("null".to_owned());
        Ok(())
    }

    fn visit_bool<E: Error>(self, value: bool) -> Result<(), E> {
        self.add(value.to_string());
        Ok(())
    }

    fn visit_i64<E: Error>(self, value: i64) -> Result<(), E> {
        self.add(value.to_string());
        Ok(())
    }

    fn visit_u64<E: Error>(self, value: u64) -> Result<(), E> {
        match i64::try_from(value) {
            Ok(value) => self.visit_i64(value),
            Err(_) => self.visit_f64(num_traits::AsPrimitive::as_(value)),
        }
    }

    fn visit_f64<E: Error>(self, value: f64) -> Result<(), E> {
        self.add(java_double(value));
        Ok(())
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<(), E> {
        self.add(value.to_owned());
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<(), A::Error> {
        let path = format!("{}{{}}", self.path);
        while items
            .next_element_seed(Below {
                path: &path,
                found: self.found,
                is_value: self.is_value,
            })?
            .is_some()
        {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<(), A::Error> {
        while let Some(name) = fields.next_key::<String>()? {
            let path = match (self.path, name.as_str()) {
                ("", _) => name,
                (_, "") => self.path.to_owned(),
                _ => format!("{}.{name}", self.path),
            };
            fields.next_value_seed(Below {
                path: &path,
                found: self.found,
                is_value: self.is_value,
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
