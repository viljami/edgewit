//! `suggest_field` with `suggest_text`, `suggest_mode` and `suggest_size`: a `term` suggester named like its field, in place of
//! the body's `suggest` (ADR 0358).
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use axum::body::Bytes;
use serde_json::json;

use super::timeout::with;
use crate::{error::OpenSearchError, params};

/// The parameter that asks for suggestions.
pub(super) const FIELD: &str = "suggest_field";

/// Those that OpenSearch knows only beside [`FIELD`].
const MORE: &[&str] = &["suggest_text", "suggest_mode", "suggest_size"];

/// The parameters that `query` may have for its suggestions.
pub(super) fn params(query: &[(String, String)]) -> &'static [&'static str] {
    if params::last(query, FIELD).is_some() {
        MORE
    } else {
        &[]
    }
}

/// `body` with the suggester of `query`. Without a `suggest_text`, the words of `q` are looked at.
///
/// # Errors
///
/// A 400 for an unknown mode, a size below 1 and an empty field.
pub(super) fn apply(query: &[(String, String)], body: Bytes) -> Result<Bytes, OpenSearchError> {
    let Some(field) = params::last(query, FIELD) else {
        return Ok(body);
    };
    let text = params::last(query, MORE[0]).or_else(|| params::last(query, "q"));
    let size = params::int(query, MORE[2])?.unwrap_or(5);
    let mode = params::last(query, MORE[1]).unwrap_or("missing");
    let refused = if field.is_empty() {
        Some("suggestion field name is empty".to_owned())
    } else if size < 1 {
        Some("size must be positive".to_owned())
    } else if !["missing", "popular", "always"].contains(&mode.to_lowercase().as_str()) {
        Some(format!(
            "No enum constant org.opensearch.search.suggest.term.TermSuggestionBuilder.SuggestMode.{}",
            mode.to_uppercase()
        ))
    } else {
        None
    };
    if let Some(reason) = refused {
        return Err(OpenSearchError::illegal_argument(reason));
    }
    let mut suggester = json!({
        "term": {"field": field, "size": size, "suggest_mode": mode.to_lowercase()}
    });
    if let Some(text) = text {
        suggester["text"] = text.into();
    }
    Ok(with(&body, "suggest", &json!({field: suggester})).into())
}

#[cfg(test)]
mod tests;
