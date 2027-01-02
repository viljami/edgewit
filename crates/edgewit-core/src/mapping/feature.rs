//! The parameters of `rank_feature` and `rank_features` (ADR 0233).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/rank/>

use serde_json::Value;

use super::{FieldType, Mappings, Options, access::is_off, copies, given, sparse};
use crate::error::IndexError;

const IMPACT: &str = "positive_score_impact";

/// Whether `field` holds numbers that only a `rank_feature` query reads.
#[must_use]
pub fn is_feature(field: &FieldType) -> bool {
    matches!(
        field,
        FieldType::RankFeature | FieldType::RankFeatures | FieldType::SparseVector
    )
}

/// Reads `param` into `options`; `false` for one that the types do not have.
///
/// # Errors
///
/// OpenSearch's for a value that it refuses.
pub(super) fn set(
    options: &mut Options,
    path: &str,
    (name, field): (&str, &FieldType),
    param: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    let is_sparse = matches!(field, FieldType::SparseVector);
    match param {
        sparse::METHOD if is_sparse => sparse::set(options, path, name, value),
        IMPACT if is_sparse => Ok(false),
        IMPACT if value.is_null() => Err(given::null(IMPACT, name, field.name())),
        IMPACT => {
            if !given::flag(value)? {
                let options = options.entry(path.to_owned()).or_default();
                options.insert(IMPACT.to_owned(), false.into());
            }
            Ok(true)
        }
        copies::PARAM | given::META => given::set(options, path, (name, field), param, value),
        // Read and forgotten by OpenSearch.
        "boost" | "doc_values" | "index" | "index_options" | "similarity" | "store" => Ok(true),
        _ => Ok(false),
    }
}

/// What a change of the `field` at `path` keeps, as OpenSearch shows it when it would change.
pub(super) fn fixed(
    options: &Options,
    path: &str,
    field: &FieldType,
) -> Option<(&'static str, String)> {
    (is_feature(field) && !matches!(field, FieldType::SparseVector))
        .then(|| (IMPACT, (!is_off(options.get(path), IMPACT)).to_string()))
}

impl Mappings {
    /// Whether less is better for the numbers of the field at `path`.
    #[must_use]
    pub fn is_inverse(&self, path: &str) -> bool {
        is_off(self.options.get(path), IMPACT)
    }
}

#[cfg(test)]
mod tests;
