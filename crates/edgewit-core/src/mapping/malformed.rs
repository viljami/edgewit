//! `ignore_malformed`: whether a document keeps its other values when one does not fit its field (ADR 0162). A field's own
//! parameter goes before the index's `index.mapping.ignore_malformed`.
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/ignore-malformed/>

use serde_json::Value;

use super::{FieldType, Mappings, Options};
use crate::{analysis::params, error::IndexError};

pub(super) const PARAM: &str = "ignore_malformed";

/// Reads `param` of the field `name` at `path` into `options`; `false` when it is not `ignore_malformed` or the field's
/// type does not have it.
///
/// # Errors
///
/// OpenSearch's for a value that is neither `true` nor `false`.
pub(super) fn set(
    options: &mut Options,
    path: &str,
    (name, field): (&str, &FieldType),
    param: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    if param != PARAM || !has(field) {
        return Ok(false);
    }
    let point = matches!(field, FieldType::GeoPoint);
    if value.is_null() && !point {
        return Err(IndexError::mapper_parsing(format!(
            "[{PARAM}] on mapper [{name}] of type [{}] must not have a [null] value",
            field.name()
        )));
    }
    let given = params::text(value);
    let flag = given.parse::<bool>().map_err(|_| {
        IndexError::illegal_argument(if point {
            format!("Could not convert [{name}.{PARAM}] to boolean")
        } else {
            format!("Failed to parse value [{given}] as only [true] or [false] are allowed.")
        })
    })?;
    options
        .entry(path.to_owned())
        .or_default()
        .insert(PARAM.to_owned(), flag.into());
    Ok(true)
}

fn has(field: &FieldType) -> bool {
    !matches!(
        field,
        FieldType::Keyword
            | FieldType::Text(_)
            | FieldType::Completion(_)
            | FieldType::Binary(_)
            | FieldType::Hll(_)
            | FieldType::Boolean
            | FieldType::Object(_)
            | FieldType::FlatObject
            | FieldType::RankFeature
            | FieldType::RankFeatures
            | FieldType::SparseVector
            | FieldType::Percolator
    )
}

/// Forgets the parameter of the field at `path`, as an update that does not mention it does.
pub(super) fn reset(options: &mut Options, path: &str) {
    if let Some(options) = options.get_mut(path) {
        options.remove(PARAM);
    }
}

/// How an index takes the values of its documents, unless a field says otherwise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Skips {
    /// Values that do not fit their field (`index.mapping.ignore_malformed`).
    pub malformed: bool,
    /// Fields whose value the mapping cannot take (`index.mapping.ignore_conflicts`, [`crate::fields::Conflicts`]).
    pub conflicts: bool,
    /// Numbers are only taken as numbers, and integers without a fraction (`index.mapping.coerce: false`).
    pub strict: bool,
}

impl Mappings {
    /// Whether a value that does not fit the field at `path` is skipped, instead of refused with its document.
    #[must_use]
    pub fn skips_malformed(&self, path: &str) -> bool {
        self.options
            .get(path)
            .and_then(|options| options.get(PARAM))
            .and_then(Value::as_bool)
            .unwrap_or(self.skips.malformed)
    }

    /// Whether a document may have an `_ignored`.
    #[must_use]
    pub fn may_skip_malformed(&self) -> bool {
        self.skips.malformed
            || self.skips.conflicts
            || self
                .options
                .values()
                .any(|options| options.get(PARAM) == Some(&Value::Bool(true)))
    }
}
