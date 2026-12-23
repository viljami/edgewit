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
    let refused = match param {
        "norms" if is_on(value) => {
            "Norms cannot be enabled on for match_only_text field".to_owned()
        }
        "index_phrases" if is_on(value) => {
            "Index phrases cannot be enabled on for match_only_text field. Use text field instead"
                .to_owned()
        }
        "index_prefixes" if !value.is_null() => {
            "Index prefixes cannot be enabled on for match_only_text field. Use text field instead"
                .to_owned()
        }
        "index_options" if value != "docs" => format!(
            "Unknown value [{}] for field [index_options] - accepted values are [docs]",
            params::text(value)
        ),
        "norms" | "index_phrases" | "index_prefixes" | "index_options" | "doc_values" => {
            return Ok(Some(true));
        }
        "ignore_above" => return Ok(Some(false)),
        _ => return Ok(None),
    };
    Err(IndexError::mapper_parsing(refused))
}

fn is_on(value: &Value) -> bool {
    *value == Value::Bool(true) || value == "true"
}

#[cfg(test)]
mod tests;
