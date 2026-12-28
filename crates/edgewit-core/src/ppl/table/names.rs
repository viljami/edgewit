//! The commands that keep, drop, name and take apart columns (ADR 0048, ADR 0408): `fields`, `rename`, `flatten` and
//! `transpose`.

use serde_json::{Map, Value};

use super::{Column, Table, column};
use crate::{
    catalog::glob_matches,
    fields,
    mapping::FieldType,
    ppl::{illegal, refused},
    sql::{SqlError, kind::Kind, rows},
};

/// Whether `name` is of what a hit has besides its fields.
pub(super) fn is_of_hit(name: &str) -> bool {
    matches!(name, fields::ID | fields::INDEX | rows::SCORE)
}

/// Whether a column is an object of the index.
fn is_object(shown: &Column) -> bool {
    matches!(shown.kind, Kind::Field(FieldType::Object(_)))
}

fn text() -> Kind {
    FieldType::Keyword.into()
}

impl Table {
    /// Only the columns that `names` name, in their order, each once.
    pub(super) fn keep(mut self, names: &[String]) -> Result<Self, SqlError> {
        if !matches!(names, [every] if every == "*") {
            self.columns = self.named(names)?;
        }
        self.available.clone_from(&self.columns);
        Ok(self)
    }

    /// The columns that `names` do not name. A dropped object leaves the fields in it that are not dropped too, in its
    /// place.
    pub(super) fn drop(mut self, names: &[String]) -> Result<Self, SqlError> {
        let dropped = self.named(names)?;
        let is_dropped = |shown: &Column| {
            !is_of_hit(&shown.name) && dropped.iter().any(|gone| gone.name == shown.name)
        };
        if self
            .available
            .iter()
            .all(|shown| is_of_hit(&shown.name) || is_dropped(shown))
        {
            return Err(illegal(
                "Invalid field exclusion: operation would exclude all fields from the result set",
            ));
        }
        let mut kept = Vec::new();
        for shown in &self.columns {
            if !is_dropped(shown) {
                kept.push(shown.clone());
            } else if is_object(shown) {
                let prefix = format!("{}.", shown.name);
                let inner = self.available.iter().filter(|field| {
                    field.name.starts_with(&prefix) && !is_object(field) && !is_dropped(field)
                });
                kept.extend(inner.cloned());
            }
        }
        self.columns = kept;
        self.available.clone_from(&self.columns);
        Ok(self)
    }

    /// The fields that `names` name: a pattern those that it matches, but nothing of the hit.
    fn named(&self, names: &[String]) -> Result<Vec<Column>, SqlError> {
        let mut found: Vec<Column> = Vec::new();
        for name in names {
            let fields = if name.contains('*') {
                let fields = self
                    .available
                    .iter()
                    .filter(|field| !is_of_hit(&field.name) && glob_matches(name, &field.name));
                fields.cloned().collect()
            } else {
                vec![self.field(name)?]
            };
            for field in fields {
                if found.iter().all(|known| known.name != field.name) {
                    found.push(field);
                }
            }
        }
        match names.iter().find(|name| name.contains('*')) {
            Some(pattern) if found.is_empty() => Err(illegal(format!(
                "wildcard pattern [{pattern}] matches no fields"
            ))),
            _ => Ok(found),
        }
    }

    /// Each field that a name or a pattern names, under its new name; what had that name before is gone. One that names
    /// nothing changes nothing else.
    pub(super) fn rename(mut self, pairs: &[(String, String)]) -> Result<Self, SqlError> {
        for (from, to) in pairs {
            let stars = |pattern: &str| pattern.matches('*').count();
            if from.contains('*') && stars(from) != stars(to) {
                return Err(refused(
                    "SemanticCheckException",
                    "Source and target patterns have different wildcard counts",
                ));
            }
            if from.contains("**") && from != to && !from.trim_matches('*').is_empty() {
                return Err(illegal(
                    "Consecutive wildcards in pattern are not supported",
                ));
            }
            let matching: Vec<(String, String)> = self
                .available
                .iter()
                .filter(|field| !from.contains('*') || !is_of_hit(&field.name))
                .filter_map(|field| Some((field.name.clone(), renamed(from, to, &field.name)?)))
                .collect();
            if matching.is_empty() {
                self.forget(to);
            }
            for (old, new) in matching {
                if old != new {
                    self.forget(&new);
                    self.call(&old, &new);
                }
            }
        }
        Ok(self)
    }

    /// The field `old` under the name `new`.
    fn call(&mut self, old: &str, new: &str) {
        for field in self.available.iter_mut().chain(self.columns.iter_mut()) {
            if field.name == old {
                new.clone_into(&mut field.name);
            }
        }
        for row in &mut self.rows {
            if let Some(value) = row.remove(old) {
                row.insert(new.to_owned(), value);
            }
        }
        // The fields of an object go by its new name too, and keep their old one.
        let prefix = format!("{old}.");
        let below: Vec<(String, Column)> = self
            .available
            .iter()
            .filter_map(|field| {
                let name = field.name.strip_prefix(&prefix)?;
                let named = column(format!("{new}.{name}"), field.kind.clone());
                Some((field.name.clone(), named))
            })
            .collect();
        for (from, field) in below {
            self.forget(&field.name);
            for row in &mut self.rows {
                if let Some(value) = row.get(&from).cloned() {
                    row.insert(field.name.clone(), value);
                }
            }
            self.available.push(field);
        }
    }

    /// Takes the field `name` away.
    pub(super) fn forget(&mut self, name: &str) {
        for fields in [&mut self.columns, &mut self.available] {
            fields.retain(|field| field.name != name);
        }
        for row in &mut self.rows {
            row.remove(name);
        }
    }

    /// The fields in the object `name` as fields of their own, under their names in it or `aliases`.
    pub(super) fn flatten(
        mut self,
        name: &str,
        aliases: Option<&[String]>,
    ) -> Result<Self, SqlError> {
        let prefix = format!("{name}.");
        let inner: Vec<Column> = self
            .available
            .iter()
            .filter(|field| field.name.starts_with(&prefix))
            .cloned()
            .collect();
        let names: Vec<String> = match aliases {
            Some(aliases) if aliases.len() != inner.len() => {
                let expected: Vec<&str> = inner.iter().map(|field| field.name.as_str()).collect();
                return Err(illegal(format!(
                    "The number of aliases has to match the number of flattened fields. Expected {} ({}), got {} ({})",
                    expected.len(),
                    expected.join(", "),
                    aliases.len(),
                    aliases.join(", ")
                )));
            }
            Some(aliases) => aliases.to_vec(),
            None => inner
                .iter()
                .map(|field| field.name[prefix.len()..].to_owned())
                .collect(),
        };
        for (field, name) in inner.into_iter().zip(names) {
            let values = self
                .rows
                .iter()
                .map(|row| row.get(&field.name).cloned().unwrap_or_default())
                .collect();
            self.add(&name, field.kind, values);
        }
        Ok(self)
    }

    /// A row for each column, whose name `shown` has, and a column for each of the first `count` rows.
    pub(super) fn transpose(self, count: u64, shown: &str) -> Result<Self, SqlError> {
        if let Some(object) = self.columns.iter().find(|field| is_object(field)) {
            return Err(illegal(format!(
                "Cannot transpose the object [{}]",
                object.name
            )));
        }
        let count = usize::try_from(count).unwrap_or(usize::MAX);
        let names = rows::hash_order(
            self.columns
                .iter()
                .map(|field| field.name.clone())
                .collect(),
        );
        let numbered: Vec<String> = (1..=count).map(|number| format!("row {number}")).collect();
        let rows = names
            .into_iter()
            .map(|name| {
                let values = self.rows.iter().map(|row| row.get(&name));
                let mut row: Map<String, Value> = numbered
                    .iter()
                    .cloned()
                    .zip(values.map(|value| value.map_or(Value::Null, written)))
                    .collect();
                row.insert(shown.to_owned(), name.into());
                row
            })
            .collect();
        let columns: Vec<Column> = std::iter::once(shown.to_owned())
            .chain(numbered)
            .map(|name| column(name, text()))
            .collect();
        Ok(Self {
            aliases: Vec::new(),
            extracted: Vec::new(),
            wrapped: None,
            available: columns.clone(),
            columns,
            rows,
            ordered: false,
        })
    }
}

/// A value as Java's SQL writes it in a text.
pub(super) fn written(value: &Value) -> Value {
    match value {
        Value::Null => Value::Null,
        Value::String(text) => text.clone().into(),
        Value::Bool(value) => (if *value { "TRUE" } else { "FALSE" }).into(),
        other => other.to_string().into(),
    }
}

/// The name that `from` gives `name` as `to`: each `*` of `to` stands for what the same one of `from` matched, which is as
/// long as it can be. `None` where `from` does not match.
fn renamed(from: &str, to: &str, name: &str) -> Option<String> {
    let Some((head, rest)) = from.split_once('*') else {
        return (from == name).then(|| to.to_owned());
    };
    let mut name = name.strip_prefix(head)?;
    if from.trim_matches('*').is_empty() {
        // `*` alone, or `**`, whose first takes everything.
        return Some(to.replacen('*', name, 1).replace('*', ""));
    }
    // The last ones first: what follows a `*` is found at its last place.
    let mut taken = Vec::new();
    let mut parts: Vec<&str> = rest.split('*').collect();
    let last = parts.pop()?;
    name = name.strip_suffix(last)?;
    for part in parts.into_iter().rev() {
        let at = name.rfind(part)?;
        taken.push(&name[at + part.len()..]);
        name = &name[..at];
    }
    taken.push(name);
    let mut new = String::new();
    for (at, part) in to.split('*').enumerate() {
        if at > 0 {
            new.push_str(taken.pop().unwrap_or_default());
        }
        new.push_str(part);
    }
    Some(new)
}

#[cfg(test)]
mod tests;
