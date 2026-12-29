//! The header of a search in a `_msearch`: its indices and options. The security layer reads the indices here too, so that
//! it checks those that are searched.

use std::time::Duration;

use edgewit_core::{error::IndexError, ingest::java, units};
use serde_json::{Map, Value, json};

use crate::search::{cancel, phases};

/// The flags, of which only `phase_took` has an effect here, and what OpenSearch calls one whose value is wrong.
const FLAGS: [(&str, Option<&str>); 4] = [
    ("request_cache", Some("request_cache")),
    ("allow_partial_search_results", Some("null")),
    ("ccs_minimize_roundtrips", None),
    (phases::PARAM, None),
];

/// The index options, which `_search` takes from its URL.
const INDEX_OPTIONS: [&str; 3] = ["ignore_unavailable", "allow_no_indices", "ignore_throttled"];

/// The other keys OpenSearch accepts.
const OTHERS: [&str; 7] = [
    "index",
    "indices",
    "search_type",
    "preference",
    "routing",
    "expand_wildcards",
    cancel::PARAM,
];

/// What the header of a search says.
#[derive(Debug, PartialEq, Eq)]
pub struct Header {
    /// Its indices, given as a name, an expression or an array of them; the request's when it names none.
    pub index: String,
    /// Whether it names them itself.
    pub names_indices: bool,
    /// The custom `routing`: only its shards are searched.
    pub routing: Option<String>,
    pub search_type: Option<String>,
    /// Those of [`INDEX_OPTIONS`] it gives, as `_search` has them in its URL.
    pub options: Vec<(String, String)>,
    /// How long it may take before it fails.
    pub limit: Option<cancel::Limit>,
    /// Whether its answer says how long each phase took.
    pub phases: bool,
    /// `request_cache`.
    pub kept: Option<bool>,
}

/// Reads the header `line` of a search in a request on the indices `default`.
///
/// # Errors
///
/// A 400 for a header that is no object, a key OpenSearch does not know, and a value it refuses.
pub fn read(line: &str, default: &str) -> Result<Header, IndexError> {
    let header: Value = if line.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(line)
            .map_err(|err| IndexError::parse(format!("Failed to parse header: {err}")))?
    };
    let header = match header {
        // OpenSearch passes over them.
        Value::Null => json!({}),
        Value::Array(items) if items.is_empty() => json!({}),
        other => other,
    };
    let Some(header) = header.as_object() else {
        return Err(IndexError::illegal_argument("the header must be an object"));
    };
    let known = |key: &&String| {
        let key = key.as_str();
        OTHERS.contains(&key)
            || INDEX_OPTIONS.contains(&key)
            || FLAGS.iter().any(|(flag, _)| *flag == key)
    };
    if let Some(key) = header.keys().find(|key| !known(key)) {
        return Err(IndexError::illegal_argument(format!(
            "key [{key}] is not supported in the metadata section"
        )));
    }
    for (flag, called) in FLAGS {
        if let Some(text) = text(header, flag) {
            check(&text, called)?;
        }
    }
    let limit = match header.get(cancel::PARAM) {
        // A number is one of milliseconds.
        Some(Value::Number(ms)) => Some(cancel::Limit(ms.as_u64().map(Duration::from_millis))),
        _ => text(header, cancel::PARAM)
            .map(|limit| units::time_value("XContentMapValues.nodeTimeValue", &limit))
            .transpose()?
            .map(cancel::Limit),
    };
    let phases = text(header, phases::PARAM).map_or_else(phases::default, |text| text == "true");
    let mut options = Vec::new();
    for name in INDEX_OPTIONS {
        // An empty one leaves the default.
        if let Some(text) = text(header, name).filter(|text| !text.is_empty()) {
            check(&text, Some(name))?;
            options.push((name.to_owned(), text));
        }
    }
    let named = named(header);
    Ok(Header {
        names_indices: named.as_ref().is_some_and(|index| !index.is_empty()),
        index: indices(header, named, default)?,
        kept: text(header, "request_cache").map(|text| text == "true"),
        routing: text(header, "routing"),
        search_type: text(header, "search_type"),
        options,
        limit,
        phases,
    })
}

/// The index expression in `header`.
fn named(header: &Map<String, Value>) -> Option<String> {
    ["index", "indices"]
        .iter()
        .find_map(|name| list(header, name))
}

/// The index expression `named` with the header's states, `default` without one. An empty one is every index.
fn indices(
    header: &Map<String, Value>,
    named: Option<String>,
    default: &str,
) -> Result<String, IndexError> {
    let index = match named {
        Some(index) if index.is_empty() => "_all".to_owned(),
        Some(index) => index,
        None => default.to_owned(),
    };
    match list(header, "expand_wildcards") {
        Some(states) => crate::wildcards::expanding(&states, &index),
        None => Ok(index),
    }
}

/// The value of `name` as Java writes it, which is what OpenSearch reads; `None` for `null`.
fn text(header: &Map<String, Value>, name: &str) -> Option<String> {
    let value = header.get(name).filter(|value| !value.is_null())?;
    Some(java::to_string(value))
}

/// [`text`], with the items of an array between commas.
fn list(header: &Map<String, Value>, name: &str) -> Option<String> {
    match header.get(name) {
        Some(Value::Array(items)) => {
            let items: Vec<String> = items.iter().map(java::to_string).collect();
            Some(items.join(","))
        }
        _ => text(header, name),
    }
}

/// Refuses a flag that is neither `true` nor `false`, by the name it is `called`.
fn check(text: &str, called: Option<&str>) -> Result<(), IndexError> {
    if matches!(text, "true" | "false") {
        return Ok(());
    }
    let refused = IndexError::illegal_argument(format!(
        "Failed to parse value [{text}] as only [true] or [false] are allowed."
    ));
    Err(match called {
        Some(name) => {
            IndexError::illegal_argument(format!("Could not convert [{name}] to boolean"))
                .with_caused_by(refused)
        }
        None => refused,
    })
}

#[cfg(test)]
mod tests;
