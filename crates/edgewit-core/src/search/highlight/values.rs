//! The values of a document's fields, as [`super::marker`] marks them.

use std::{borrow::Cow, collections::HashMap};

use serde_json::Value;

/// The values of one field.
#[derive(Debug, Default)]
pub(super) struct Values<'a> {
    pub texts: Vec<Cow<'a, str>>,
    /// The number of each among the field's values, `null`s included.
    pub places: Vec<usize>,
}

impl Values<'_> {
    /// The value with the number `place`.
    pub fn at(&self, place: usize) -> &str {
        let index = self.places.binary_search(&place);
        index.map_or("", |index| &self.texts[index])
    }
}

/// Each dotted path of `source` with all its strings, numbers and booleans, arrays flattened: a phrase may go from one
/// value to the next.
pub(super) fn of(source: &Value) -> Vec<(String, Values<'_>)> {
    let mut found = Vec::new();
    flatten("", source, &mut found);
    let mut paths: Vec<(String, Values<'_>)> = Vec::new();
    let mut places = HashMap::new();
    for (path, value) in found {
        let (path_place, count) = places.entry(path).or_insert_with_key(|path| {
            paths.push((path.clone(), Values::default()));
            (paths.len() - 1, 0)
        });
        if let Some(value) = value {
            let values = &mut paths[*path_place].1;
            values.texts.push(value);
            values.places.push(*count);
        }
        *count += 1;
    }
    paths
}

/// The leaves of `value` by path; `None` for a `null`.
fn flatten<'a>(prefix: &str, value: &'a Value, out: &mut Vec<(String, Option<Cow<'a, str>>)>) {
    let text = match value {
        Value::Object(object) => {
            for (key, value) in object {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(&path, value, out);
            }
            return;
        }
        Value::Array(items) => {
            for item in items {
                flatten(prefix, item, out);
            }
            return;
        }
        Value::String(text) => Some(text.into()),
        Value::Number(_) | Value::Bool(_) => Some(value.to_string().into()),
        Value::Null => None,
    };
    out.push((prefix.to_owned(), text));
}
