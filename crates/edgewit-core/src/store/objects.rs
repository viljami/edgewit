//! How many objects each `nested` field of a document has, and how many values each object has of each field (ADR 0277).
//! With them, the values of a column are those of the objects, one after the other.

use std::collections::BTreeMap;

use tantivy::schema::OwnedValue;

use crate::{
    fields::{Indexed, Side},
    search::nested::is_under,
};

/// Ends the name in [`super::NORMS`] of how many objects a `nested` field has: a number in every document.
pub const COUNT: &str = "\u{1E}o";
/// Ends the name in [`super::NORMS`] of how many values each object has of a field: a number for each object, unless
/// each has one value or none has any. In a document with values outside of objects, there is a number more than objects.
/// The objects of a `nested` field in another are its values too, and there is a number for each whenever there is one
/// (ADR 0281).
pub const EACH: &str = "\u{1E}v";

/// How many objects of a `nested` field there are so far, and whether the last one is still open.
type Seen = (usize, bool);

/// The values of one field.
struct Values<'a> {
    /// The `nested` field whose objects have them.
    of: &'a str,
    /// How many each object has, up to the last with one.
    counts: Vec<i64>,
    /// Whether one is in no object.
    is_mixed: bool,
}

/// The value for them in `values`, or `None` in an index without `nested` fields.
#[must_use]
pub(super) fn json_object(values: &[(String, Indexed)]) -> Option<OwnedValue> {
    let mut objects: BTreeMap<&str, Seen> = BTreeMap::new();
    for (path, value) in values {
        if matches!(value, Indexed::Object(_)) {
            objects.insert(path, (0, false));
        }
    }
    if objects.is_empty() {
        return None;
    }
    let mut fields: BTreeMap<&str, Values<'_>> = BTreeMap::new();
    for (path, value) in values {
        match value {
            Indexed::Object(side) => {
                if let Some((count, is_open)) = objects.get_mut(path.as_str()) {
                    *is_open = *side == Side::Start;
                    *count += usize::from(*is_open);
                }
                if *side == Side::Start {
                    add(&mut fields, &objects, path);
                }
            }
            // The columns of these hold no value for each value.
            Indexed::Text(..) | Indexed::Vector { .. } | Indexed::Range(_) => {}
            _ => add(&mut fields, &objects, path),
        }
    }
    let list =
        |counts: Vec<i64>| OwnedValue::Array(counts.into_iter().map(OwnedValue::I64).collect());
    let mut out: Vec<(String, OwnedValue)> = Vec::new();
    for (path, mut field) in fields {
        let (count, _) = objects[field.of];
        let is_one_each = field.counts.len() == count && field.counts.iter().all(|held| *held == 1);
        if !is_one_each || field.is_mixed || objects.contains_key(path) {
            field.counts.resize(count + usize::from(field.is_mixed), 0);
            out.push((format!("{path}{EACH}"), list(field.counts)));
        }
    }
    out.extend(objects.into_iter().map(|(path, (count, _))| {
        let count = i64::try_from(count).unwrap_or(i64::MAX);
        (format!("{path}{COUNT}"), OwnedValue::I64(count))
    }));
    Some(OwnedValue::Object(out))
}

/// Adds a value of the field at `path` to `fields`, in the last of the `objects` around it.
fn add<'a>(
    fields: &mut BTreeMap<&'a str, Values<'a>>,
    objects: &BTreeMap<&'a str, Seen>,
    path: &'a str,
) {
    let around = objects.iter().filter(|(of, _)| is_under(path, of));
    let Some((of, (count, is_open))) = around.max_by_key(|(of, _)| of.len()) else {
        return;
    };
    let field = fields.entry(path).or_insert_with(|| Values {
        of,
        counts: Vec::new(),
        is_mixed: false,
    });
    if *is_open {
        field.counts.resize(*count, 0);
        field.counts[count - 1] += 1;
    } else {
        field.is_mixed = true;
    }
}

#[cfg(test)]
mod tests;
