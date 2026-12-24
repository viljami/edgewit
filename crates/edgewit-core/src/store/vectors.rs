//! Where vectors are kept (ADR 0187): as whole numbers ([`packed`]) in the columns of [`super::NORMS`], which has no
//! inverted index. The vectors of a document's `nested` objects follow each other there. Next to them are their
//! [`sketch`]es, when the field has any.

use std::collections::BTreeMap;

use tantivy::schema::OwnedValue;

use crate::{
    fields::Indexed,
    vector::{packed, sketch},
};

/// Where the sketches of the vectors at `path` are. A field with vectors has none below it, so no other is there.
#[must_use]
pub fn sketch_path(path: &str) -> String {
    format!("{path}.sketch")
}

/// The value for the vectors in `values`, or `None` when there are none.
#[must_use]
pub fn json_object(values: &[(String, Indexed)]) -> Option<OwnedValue> {
    let mut by_path: BTreeMap<String, Vec<OwnedValue>> = BTreeMap::new();
    for (path, value) in values {
        let Indexed::Vector {
            data_type,
            vector,
            is_sketched,
        } = value
        else {
            continue;
        };
        let mut keep = |path: String, words: Vec<u64>| {
            let words = words.into_iter().map(OwnedValue::U64);
            by_path.entry(path).or_default().extend(words);
        };
        if *is_sketched {
            keep(sketch_path(path), sketch::pack(vector));
        }
        keep(path.clone(), packed::pack(*data_type, vector));
    }
    let columns = by_path.into_iter();
    let columns = columns.map(|(path, words)| (path, OwnedValue::Array(words)));
    let columns: Vec<_> = columns.collect();
    (!columns.is_empty()).then_some(OwnedValue::Object(columns))
}
