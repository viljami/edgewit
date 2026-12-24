//! The `_fields` JSON value of one document (ADR 0006): every mapped value but `text` by its dotted path.

use std::collections::BTreeMap;

use tantivy::schema::OwnedValue;

use crate::{decimal::half, fields::Indexed};

/// The `_fields` value: one key per dotted path (expanded by tantivy), an array when a path has several values;
/// `None` without such values. `text` values go to [`super::text::json_objects`].
pub(super) fn json_object(values: &[(String, Indexed)]) -> Option<OwnedValue> {
    let mut by_path: BTreeMap<&str, Vec<OwnedValue>> = BTreeMap::new();
    for (path, value) in values {
        let value = match value {
            Indexed::Keyword(text) => OwnedValue::Str(text.clone()),
            Indexed::Long(number) | Indexed::Date(number) | Indexed::Nanos(number) => {
                OwnedValue::I64(*number)
            }
            Indexed::Unsigned(number) => OwnedValue::U64(*number),
            Indexed::Double(number) => OwnedValue::F64(*number),
            Indexed::Half(number) => OwnedValue::F64(half(*number).unwrap_or_default()),
            Indexed::Bool(flag) => OwnedValue::Bool(*flag),
            Indexed::Text(..) | Indexed::Vector { .. } => continue,
            // That it is there: `_norms` has the shape.
            Indexed::Shape(_) => OwnedValue::Bool(true),
        };
        by_path.entry(path).or_default().push(value);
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
