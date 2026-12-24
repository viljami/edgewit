//! `match_only_text` (ADR 0196): `text` whose words score 1 however often they occur and however long the text is.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/match-only-text/>

use serde_json::Value;

use crate::{analysis::params, error::IndexError};

pub(super) const MATCH_ONLY: &str = "match_only_text";

/// Reads what the type says of its own parameters: `true` for one that may say only what holds anyway, `false` for one
/// that `text` has and this type does not, and `None` for one that it reads as `text` does.
///
/// # Errors
///
/// OpenSearch's `mapper_parsing_exception` for one that asks for what the type leaves out.
pub(super) fn set(param: &str, value: &Value) -> Result<Option<bool>, IndexError> {
    match param {
        "index_options" if value != "docs" => Err(IndexError::mapper_parsing(format!(
            "Unknown value [{}] for field [index_options] - accepted values are [docs]",
            params::text(value)
        ))),
        "index_options" | "doc_values" => Ok(Some(true)),
        "ignore_above" => Ok(Some(false)),
        _ => Ok(None),
    }
}

/// OpenSearch's error for `what` the type leaves out, which ends with `end`.
pub(super) fn refused(what: &str, end: &str) -> IndexError {
    IndexError::mapper_parsing(format!(
        "{what} cannot be enabled on for match_only_text field{end}"
    ))
}

#[cfg(test)]
mod tests;
