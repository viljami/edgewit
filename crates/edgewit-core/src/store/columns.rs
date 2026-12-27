//! The `keyword` values that have no term (ADR 0231): in the columns of [`super::NORMS`], which has no inverted index. A
//! path with them has nothing else there. The keys of `version` values are there too (ADR 0390).

use std::collections::BTreeMap;

use tantivy::schema::OwnedValue;

use crate::fields::Indexed;

/// The value for them in `values`, or `None` when there are none.
#[must_use]
pub(super) fn json_object(values: &[(String, Indexed)]) -> Option<OwnedValue> {
    let mut by_path: BTreeMap<&str, Vec<OwnedValue>> = BTreeMap::new();
    for (path, value) in values {
        let text = match value {
            Indexed::Column(text) => text.clone(),
            Indexed::Version(version) => version.key(),
            _ => continue,
        };
        let texts = by_path.entry(path).or_default();
        texts.push(OwnedValue::Str(text));
    }
    let columns = by_path.into_iter();
    let columns = columns.map(|(path, texts)| (path.to_owned(), OwnedValue::Array(texts)));
    let columns: Vec<_> = columns.collect();
    (!columns.is_empty()).then_some(OwnedValue::Object(columns))
}
