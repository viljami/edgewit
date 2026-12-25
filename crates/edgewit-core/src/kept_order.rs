//! The order in which an index keeps its documents: `index.sort` (ADR 0273). Each document has a key, and tantivy writes
//! and merges segments in the order of the keys. A search that sorts the same way stops after its first hits.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::{
    error::IndexError,
    fields::{self, Indexed},
    mapping::{FieldType, Mappings},
    search::{
        request::{Missing, SortMode, SortSpec},
        sort::{Key, SortField, written},
    },
};

/// One field that the documents are ordered by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub field: String,
    pub descending: bool,
    /// Which of several values counts: the smallest ascending and the largest descending, when it is not given.
    pub mode: Option<SortMode>,
    /// Where the documents without a value are.
    pub missing: Missing,
}

/// What an index orders its documents by; nothing when it keeps them as they come.
pub type Order = Arc<Vec<Entry>>;

impl Entry {
    fn spec(&self) -> SortSpec {
        SortSpec {
            mode: self.mode,
            missing: self.missing.clone(),
            ..SortSpec::new(&self.field, self.descending)
        }
    }

    /// Checks that `mappings`, of the index `index`, have the field with values that order documents.
    fn check(&self, mappings: &Mappings) -> Result<(), IndexError> {
        let path = self.field.as_str();
        let refused =
            |what: &str| IndexError::illegal_argument(format!("{what} index sort field:[{path}]"));
        if path == fields::ID {
            return Err(refused("invalid"));
        }
        match fields::lookup(mappings, path) {
            None | Some(FieldType::Object(_)) => return Err(refused("unknown")),
            Some(_) if type_of(mappings, path) == "flat_object" => return Err(refused("invalid")),
            Some(_) => {}
        }
        fields::with_doc_values(mappings, path)
            .map_err(|cause| refused("docvalues not found for").with_caused_by(cause))?;
        if !orders(type_of(mappings, path)) {
            return Err(refused("invalid"));
        }
        SortField::kept(&[self.spec()], mappings).map(drop)
    }
}

/// Whether OpenSearch orders an index by values of the type `name`, or says itself why it does not.
fn orders(name: &str) -> bool {
    !matches!(
        name,
        "text"
            | "half_float"
            | "scaled_float"
            | "unsigned_long"
            | "wildcard"
            | "constant_keyword"
            | "join"
            | "integer_range"
            | "long_range"
            | "float_range"
            | "double_range"
            | "date_range"
            | "ip_range"
    )
}

/// The type of the field at `path`, which exists, under its own name or another.
fn type_of(mappings: &Mappings, path: &str) -> &'static str {
    let path = mappings.target(path);
    let field = fields::lookup(mappings, &path);
    field.map_or("", |field| mappings.type_name(&path, field))
}

/// Checks that `mappings`, of the index `index`, have what `order` names.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for the first field that cannot order documents.
pub fn check(order: &[Entry], mappings: &Mappings, index: &str) -> Result<(), IndexError> {
    let nested = |entry: &&Entry| {
        mappings
            .nested_scope(&mappings.target(&entry.field))
            .is_some()
    };
    if let Some(entry) = order.iter().find(nested) {
        return Err(IndexError::illegal_argument(format!(
            "index sorting on nested fields is not supported: found nested sort field [{}] in [{index}]",
            entry.field
        )));
    }
    order.iter().try_for_each(|entry| entry.check(mappings))
}

/// How the documents of an index are ordered.
///
/// # Errors
///
/// `mappings` lack a field of `order`.
pub fn fields(order: &[Entry], mappings: &Mappings) -> Result<Vec<SortField>, IndexError> {
    let specs: Vec<SortSpec> = order.iter().map(Entry::spec).collect();
    SortField::kept(&specs, mappings)
}

/// How `GET /_segments` shows the order of an index: `missing` is what a document without a value counts as.
#[must_use]
pub fn shown(mappings: &Mappings) -> Vec<Value> {
    let entries = mappings.order.iter();
    entries
        .map(|entry| {
            let is_largest = entry.descending == (entry.missing == Missing::First);
            let mode = match entry.mode {
                Some(SortMode::Max) => "max",
                None if entry.descending => "max",
                _ => "min",
            };
            let field = mappings.target(&entry.field);
            json!({
                "field": field,
                "mode": mode,
                "missing": bound(type_of(mappings, &field), is_largest),
                "reverse": entry.descending,
            })
        })
        .collect()
}

/// The largest or the smallest value of the type `name`, as Lucene writes it.
fn bound(name: &str, is_largest: bool) -> String {
    match name {
        "long" | "date" | "date_nanos" if is_largest => i64::MAX.to_string(),
        "long" | "date" | "date_nanos" => i64::MIN.to_string(),
        "integer" | "short" | "byte" | "boolean" | "token_count" if is_largest => {
            i32::MAX.to_string()
        }
        "integer" | "short" | "byte" | "boolean" | "token_count" => i32::MIN.to_string(),
        "float" | "double" if is_largest => "Infinity".to_owned(),
        "float" | "double" => "-Infinity".to_owned(),
        _ if is_largest => "SortField.STRING_LAST".to_owned(),
        _ => "SortField.STRING_FIRST".to_owned(),
    }
}

/// The key of a document, smaller for one that comes first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// Of an index that is ordered by one number.
    Number(u64),
    Bytes(Vec<u8>),
}

/// Whether the keys of an index that is ordered by `fields` are numbers.
#[must_use]
pub fn is_number(fields: &[SortField]) -> bool {
    matches!(fields, [field] if field.kind.numeric())
}

/// The key of a document with `values` in an index that is ordered by `fields`.
#[must_use]
pub fn place(fields: &[SortField], values: &[(String, Indexed)]) -> Place {
    let keys = || {
        fields
            .iter()
            .map(|field| (field, written::key(field, values)))
    };
    if is_number(fields) {
        let numbers = keys().map(|(field, key)| number(&key, field.spec.descending));
        return Place::Number(numbers.sum());
    }
    let mut bytes = Vec::new();
    for (field, key) in keys() {
        match &key {
            Key::Text(text) => write_text(text.as_deref(), &field.spec, &mut bytes),
            key => bytes.extend(number(key, field.spec.descending).to_be_bytes()),
        }
    }
    Place::Bytes(bytes)
}

/// `key` as a number that is smaller for what comes first.
fn number(key: &Key, descending: bool) -> u64 {
    const SIGN: u64 = 1 << 63;
    let rising = match key {
        Key::Long(n) => n.cast_unsigned() ^ SIGN,
        Key::Double(n) if n.is_sign_negative() => !n.to_bits(),
        Key::Double(n) => n.to_bits() | SIGN,
        _ => 0,
    };
    if descending { !rising } else { rising }
}

/// Writes `text` so that the bytes of two texts compare as the texts do, whatever comes after them: a zero byte is
/// followed by `0xff`, and two of them end the text.
fn write_text(text: Option<&str>, spec: &SortSpec, bytes: &mut Vec<u8>) {
    let Some(text) = text else {
        bytes.push(if spec.missing == Missing::First { 0 } else { 2 });
        return;
    };
    bytes.push(1);
    let start = bytes.len();
    for byte in text.bytes() {
        bytes.push(byte);
        if byte == 0 {
            bytes.push(0xff);
        }
    }
    bytes.extend([0, 0]);
    if spec.descending {
        for byte in &mut bytes[start..] {
            *byte = !*byte;
        }
    }
}

#[cfg(test)]
mod tests;
