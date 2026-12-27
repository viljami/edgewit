//! The `_fields` JSON value of one document (ADR 0006): every mapped value but `text` by its dotted path.

use std::collections::BTreeMap;

use tantivy::schema::OwnedValue;

use crate::{decimal::half, fields::Indexed, ranges::joined};

/// The `_fields` value: one key per dotted path (expanded by tantivy), an array when a path has several values;
/// `None` without such values. `text` values go to [`super::text::json_objects`].
pub(super) fn json_object(values: &[(String, Indexed)]) -> Option<OwnedValue> {
    let mut by_path: BTreeMap<&str, Vec<OwnedValue>> = BTreeMap::new();
    let mut ranges: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (path, value) in values {
        let value = match value {
            Indexed::Keyword(text) => OwnedValue::Str(text.clone()),
            Indexed::Version(version) => OwnedValue::Str(version.shown()),
            Indexed::Long(number) | Indexed::Date(number) | Indexed::Nanos(number) => {
                OwnedValue::I64(*number)
            }
            Indexed::Unsigned(number) => OwnedValue::U64(*number),
            Indexed::Double(number) => OwnedValue::F64(*number),
            Indexed::Half(number) => OwnedValue::F64(half(*number).unwrap_or_default()),
            Indexed::Bool(flag) => OwnedValue::Bool(*flag),
            Indexed::Column(_)
            | Indexed::Text(..)
            | Indexed::Vector { .. }
            | Indexed::Object(_) => continue,
            Indexed::Range(range) => {
                ranges.entry(path).or_default().push(range);
                continue;
            }
            // That it is there: `_norms` has the shape.
            Indexed::Shape(_) => OwnedValue::Bool(true),
        };
        by_path.entry(path).or_default().push(value);
    }
    for (path, ranges) in ranges {
        let texts = joined(ranges).into_iter().map(OwnedValue::Str);
        by_path.insert(path, texts.collect());
    }
    if by_path.is_empty() {
        return None;
    }
    Some(OwnedValue::Object(
        by_path
            .into_iter()
            .map(|(path, mut values)| {
                let value = if values.len() == 1 {
                    values.remove(0)
                } else {
                    OwnedValue::Array(values)
                };
                (path.to_owned(), value)
            })
            .collect(),
    ))
}
