//! `SHOW TABLES LIKE` and `DESCRIBE TABLES LIKE ... [COLUMNS LIKE ...]` (ADR 0047): the indices and their fields,
//! in the JDBC metadata columns the SQL plugin answers with.

use serde_json::{Value, json};

use super::{
    expression::conditions::{self, Wanted},
    rows::{Column, hash_order},
};
use crate::mapping::{FieldType, Mappings, Properties};

const TABLE_COLUMNS: &[&str] = &[
    "TABLE_CAT",
    "TABLE_SCHEM",
    "TABLE_NAME",
    "TABLE_TYPE",
    "REMARKS",
    "TYPE_CAT",
    "TYPE_SCHEM",
    "TYPE_NAME",
    "SELF_REFERENCING_COL_NAME",
    "REF_GENERATION",
];

/// `DESCRIBE`'s columns and their types: `k` keyword, `i` integer, `s` short.
const FIELD_COLUMNS: &[(&str, char)] = &[
    ("TABLE_CAT", 'k'),
    ("TABLE_SCHEM", 'k'),
    ("TABLE_NAME", 'k'),
    ("COLUMN_NAME", 'k'),
    ("DATA_TYPE", 'i'),
    ("TYPE_NAME", 'k'),
    ("COLUMN_SIZE", 'i'),
    ("BUFFER_LENGTH", 'i'),
    ("DECIMAL_DIGITS", 'i'),
    ("NUM_PREC_RADIX", 'i'),
    ("NULLABLE", 'i'),
    ("REMARKS", 'k'),
    ("COLUMN_DEF", 'k'),
    ("SQL_DATA_TYPE", 'i'),
    ("SQL_DATETIME_SUB", 'i'),
    ("CHAR_OCTET_LENGTH", 'i'),
    ("ORDINAL_POSITION", 'i'),
    ("IS_NULLABLE", 'k'),
    ("SCOPE_CATALOG", 'k'),
    ("SCOPE_SCHEMA", 'k'),
    ("SCOPE_TABLE", 'k'),
    ("SOURCE_DATA_TYPE", 's'),
    ("IS_AUTOINCREMENT", 'k'),
    ("IS_GENERATEDCOLUMN", 'k'),
];

/// The places of some of them.
const COLUMN_NAME: usize = 3;
const TYPE_NAME: usize = 5;
const ORDINAL_POSITION: usize = 16;

fn column(name: &str, kind: FieldType) -> Column {
    Column::plain(name, kind)
}

/// `SHOW TABLES`' columns.
#[must_use]
pub fn table_columns() -> Vec<Column> {
    TABLE_COLUMNS
        .iter()
        .map(|name| column(name, FieldType::Keyword))
        .collect()
}

/// `SHOW TABLES`' rows: one per index of the cluster `cluster`, in name order.
#[must_use]
pub fn tables(cluster: &str, mut names: Vec<String>) -> Vec<Vec<Value>> {
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let mut row = vec![
                json!(cluster),
                Value::Null,
                json!(name),
                json!("BASE TABLE"),
            ];
            row.resize(TABLE_COLUMNS.len(), Value::Null);
            row
        })
        .collect()
}

/// `DESCRIBE`'s columns.
#[must_use]
pub fn field_columns() -> Vec<Column> {
    FIELD_COLUMNS
        .iter()
        .map(|(name, kind)| {
            let kind = match kind {
                'i' => FieldType::Integer,
                's' => FieldType::Short,
                _ => FieldType::Keyword,
            };
            column(name, kind)
        })
        .collect()
}

/// `DESCRIBE`'s rows: each field of each index (objects and the fields in them, not multi-fields) whose name
/// matches `pattern`, the indices in name order and each one's fields in the plugin's `HashMap` order, numbered from
/// 1.
#[must_use]
pub fn fields(
    cluster: &str,
    indices: &[(String, Mappings)],
    pattern: Option<&str>,
) -> Vec<Vec<Value>> {
    let mut indices: Vec<&(String, Mappings)> = indices.iter().collect();
    indices.sort_by(|left, right| left.0.cmp(&right.0));
    let mut rows = Vec::new();
    for (index, mappings) in indices {
        let mut flat = Vec::new();
        flatten(&mappings.properties, "", &mut flat);
        let names: Vec<String> = flat
            .iter()
            .map(|(name, _)| name.clone())
            .filter(|name| pattern.is_none_or(|pattern| like(name, pattern)))
            .collect();
        for (position, name) in hash_order(names).into_iter().enumerate() {
            let kind = flat
                .iter()
                .find(|(flat_name, _)| *flat_name == name)
                .map(|(_, kind)| crate::fields::lookup(mappings, &name).unwrap_or(kind))
                .map_or("unknown", FieldType::name);
            rows.push(vec![
                json!(cluster),
                Value::Null,
                json!(index),
                json!(name),
                Value::Null,
                json!(kind),
                Value::Null,
                Value::Null,
                Value::Null,
                json!(10),
                json!(2),
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                json!(position + 1),
                json!(""),
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                json!("NO"),
                json!(""),
            ]);
        }
    }
    rows
}

/// The fields of `mappings` as `DESCRIBE`'s rows with PPL's names of their types (ADR 0416), under the name `index` as it
/// was asked for and numbered from 0.
#[must_use]
pub fn described(cluster: &str, index: &str, mappings: &Mappings) -> Vec<Vec<Value>> {
    let mut rows = fields(cluster, &[(index.to_owned(), mappings.clone())], None);
    for (position, row) in rows.iter_mut().enumerate() {
        let kind = row[COLUMN_NAME].as_str().and_then(|name| {
            let kind = crate::fields::lookup(mappings, name)?;
            Some(crate::ppl::type_name(&kind.clone().into()))
        });
        if let Some(kind) = kind {
            row[TYPE_NAME] = kind.into();
        }
        row[ORDINAL_POSITION] = position.into();
    }
    rows
}

/// Every field's dotted name and type name: objects and the fields in them, without multi-fields.
pub(crate) fn flatten(properties: &Properties, prefix: &str, out: &mut Vec<(String, FieldType)>) {
    for (name, kind) in properties {
        let path = format!("{prefix}{name}");
        if let FieldType::Object(inner) = kind {
            flatten(inner, &format!("{path}."), out);
        }
        out.push((path, kind.main().clone()));
    }
}

/// SQL's `LIKE`, as a `SHOW` or `DESCRIBE` pattern reads: `%` any run, `_` one character, `*` too.
pub(super) fn like(text: &str, pattern: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    let wanted = pattern.chars().map(|c| match c {
        '%' | '*' => Wanted::Run,
        '_' => Wanted::One,
        other => Wanted::This(other),
    });
    conditions::matches(&text, &wanted.collect::<Vec<_>>())
}

#[cfg(test)]
mod tests;
