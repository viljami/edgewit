//! How much the index gets of a document that the mapping spreads over more fields: `copy_to`, multi-fields, and the pairs
//! and starts of words. A small document must not become so large that it takes the node's memory (ADR 0209), so this is
//! counted before anything is copied.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::join;
use crate::{
    analysis::kept::LONGEST,
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings, Properties, TextField, typing::Typed},
};

/// What every document may have more, in bytes.
const FREE: usize = 32 * 1024 * 1024;
/// What a document may have more for each of its own bytes.
const TIMES: usize = 4;
/// About what a value takes besides its text: its path, and its place in the list of all.
const VALUE: usize = 128;
/// How many fields an unmapped text becomes: a `text` with a `keyword`.
const NEW: usize = 2;

/// The most times that `mappings` index a value besides once.
#[must_use]
pub fn most(mappings: &Mappings) -> usize {
    fn of(mappings: &Mappings, properties: &Properties, path: &str) -> usize {
        let fields = properties.iter().map(|(name, field)| {
            let full = join(path, name);
            match field {
                FieldType::Object(inner) => of(mappings, inner, &full),
                leaf => copies(mappings, leaf, &full),
            }
        });
        fields.max().unwrap_or_default()
    }
    of(mappings, &mappings.properties, "")
}

/// Whether a mapping that indexes no value more than `most` times besides once takes any document, so that [`check`] need
/// not count.
#[must_use]
pub fn takes_all(most: usize) -> bool {
    most <= TIMES
}

/// Refuses `document` when `mappings` make too much of it.
///
/// # Errors
///
/// A `mapper_parsing_exception`, which only Edgewit has.
pub fn check(mappings: &Mappings, document: &Map<String, Value>) -> Result<(), IndexError> {
    let mut count = Count {
        mappings,
        copies: BTreeMap::new(),
        own: 0,
        more: 0,
    };
    count.object(&mappings.properties, "", document);
    let most = FREE.saturating_add(count.own.saturating_mul(TIMES));
    if count.more <= most {
        return Ok(());
    }
    Err(IndexError::mapper_parsing(format!(
        "The copy_to, fields, index_phrases and index_prefixes of the mapping make {} bytes more of this document. One \
         of its size can have {most}.",
        count.more
    )))
}

struct Count<'a> {
    mappings: &'a Mappings,
    /// How often a value at a path is indexed besides once.
    copies: BTreeMap<String, usize>,
    /// The size of the values as they were sent.
    own: usize,
    /// The size of all that is indexed besides them.
    more: usize,
}

impl Count<'_> {
    fn object(&mut self, properties: &Properties, path: &str, object: &Map<String, Value>) {
        for (key, value) in object {
            self.field(properties, path, key, value);
        }
    }

    fn field(&mut self, properties: &Properties, path: &str, key: &str, value: &Value) {
        let (head, rest) = match key.split_once('.') {
            Some((head, rest)) => (head, Some(rest)),
            None => (key, None),
        };
        let full = join(path, head);
        match (properties.get(head), rest) {
            (Some(FieldType::Object(inner)), Some(rest)) => self.field(inner, &full, rest, value),
            (Some(FieldType::Object(inner)), None) => self.objects(inner, &full, value),
            (Some(leaf), None) => {
                let copies = self.copies(leaf, full);
                let size = size(value);
                self.own = self.own.saturating_add(size);
                self.more = self.more.saturating_add(size.saturating_mul(copies));
            }
            _ => {}
        }
    }

    fn objects(&mut self, properties: &Properties, path: &str, value: &Value) {
        match value {
            Value::Object(object) => self.object(properties, path, object),
            Value::Array(items) => {
                for item in items {
                    self.objects(properties, path, item);
                }
            }
            _ => {}
        }
    }

    fn copies(&mut self, field: &FieldType, path: String) -> usize {
        if let Some(copies) = self.copies.get(&path) {
            return *copies;
        }
        let copies = copies(self.mappings, field, &path);
        self.copies.insert(path, copies);
        copies
    }
}

/// How often a value of `field` at `path` is indexed besides once, its copies included.
fn copies(mappings: &Mappings, field: &FieldType, path: &str) -> usize {
    let targets = mappings.copied_to(path).map(|target| {
        let field = fields::whole(&mappings.properties, target);
        field.map_or(NEW, |field| 1 + more(mappings, field, target))
    });
    targets.sum::<usize>() + more(mappings, field, path)
}

/// How often `field` itself, at `path`, indexes a value besides once.
fn more(mappings: &Mappings, field: &FieldType, path: &str) -> usize {
    let own = match field.main() {
        // The starts of a run are longer together than any word of it.
        FieldType::Text(TextField {
            typed: Some(Typed::Starts(_)),
            ..
        }) => LONGEST,
        FieldType::Text(TextField {
            typed: Some(Typed::Runs(size)),
            ..
        }) => usize::from(*size) - 1,
        FieldType::Text(_) => {
            // The starts of a word are half as long as the word.
            let starts = mappings.keeps_starts(path);
            usize::from(mappings.keeps_pairs(path)) * 2
                + starts.map_or(0, |lengths| (lengths.max - lengths.min) / 2 + 1)
        }
        _ => 0,
    };
    let fields = field.fields().iter();
    let fields = fields.map(|(name, field)| 1 + more(mappings, field, &join(path, name)));
    own + fields.sum::<usize>()
}

/// About how many bytes `value` keeps.
fn size(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.iter().map(size).sum(),
        Value::Object(object) => object
            .iter()
            .map(|(key, value)| key.len() + size(value))
            .sum(),
        Value::String(text) => VALUE + text.len(),
        _ => VALUE,
    }
}

#[cfg(test)]
mod tests;
