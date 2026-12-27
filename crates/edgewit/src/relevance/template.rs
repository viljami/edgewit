//! The search that a search configuration makes for one query of a query set.

use edgewit_core::mustache::{Escape, Limits, Template};
use edgewit_relevance::queries::Entry;
use serde_json::{Map, Value, json};

use crate::error::OpenSearchError;

/// The places that the text of the query takes in a template that is not Mustache. The first one is deprecated.
const PLACES: [&str; 2] = ["%SearchText%", "%queryText%"];

/// Why there is no search, in OpenSearch's words.
const UNREADABLE: &str = "Failed to build search request";

/// The body of the search that `template` gives for `entry` and that finds `size` documents.
///
/// # Errors
///
/// Why there is none.
pub(super) fn fill(template: &str, entry: &Entry, size: u64) -> Result<Value, String> {
    let text = if template.contains("{{") {
        let mut params = json!(entry.custom);
        params["queryText"] = json!(entry.text);
        let reason = |err| OpenSearchError::from(err).reason().to_owned();
        let template = Template::parse(template, Escape::Json).map_err(reason)?;
        template.render(&params, Limits::SEARCH).map_err(reason)?
    } else {
        // As a part of a JSON string, so that no text can change what the search is.
        let quoted = json!(entry.text).to_string();
        let quoted = &quoted[1..quoted.len() - 1];
        let mut filled = template.to_owned();
        for place in PLACES {
            filled = filled.replace(place, quoted);
        }
        filled
    };
    let search = serde_json::from_str::<Map<String, Value>>(&text);
    let mut search = search.map_err(|_| UNREADABLE.to_owned())?;
    search.insert("size".into(), json!(size));
    Ok(Value::Object(search))
}

#[cfg(test)]
mod tests;
