//! Strict query parameters: each route accepts only its documented parameters, like OpenSearch.

use axum::{Router, extract::Query, http::Uri};
use edgewit_core::{
    catalog::{States, as_sent},
    error::IndexError,
    suggest::did_you_mean,
    units,
};

use crate::error::OpenSearchError;

mod checked;
pub mod format;
pub mod human;
pub mod yaml;

/// Accepted on every route.
const GLOBAL: &[&str] = &["pretty"];

/// Taken off the request before it comes to its route.
const TAKEN: &[&str] = &["error_trace", "filter_path", "format", "human"];

/// Which indices a wildcard reaches ([`crate::wildcards`]).
pub(crate) const EXPAND_WILDCARDS: &str = "expand_wildcards";

/// `router` with the parameters that shape every answer, `format` and `filter_path` after `human`.
pub fn answers<S: Clone + Send + Sync + 'static>(router: Router<S>) -> Router<S> {
    format::layer(crate::filter_path::layer(human::layer(checked::layer(
        router,
    ))))
}

/// The parameters in the query of `uri`; none when it cannot be read.
#[must_use]
pub fn pairs(uri: &Uri) -> Vec<(String, String)> {
    Query::try_from_uri(uri).map_or_else(|_| Vec::new(), |Query(pairs)| pairs)
}

/// The value of the last `name` in the query, as OpenSearch reads repeated parameters.
#[must_use]
pub fn last<'a>(params: &'a [(String, String)], name: &str) -> Option<&'a str> {
    params
        .iter()
        .rev()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// The last `name` as a boolean, like OpenSearch's `paramAsBoolean`: empty means `true`, and anything other than
/// `true` or `false` (case-sensitive) is an error.
///
/// # Errors
///
/// A 400 when the value is not a boolean.
pub fn boolean(params: &[(String, String)], name: &str) -> Result<Option<bool>, OpenSearchError> {
    last(params, name)
        .map(|value| match value {
            "" | "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(OpenSearchError::illegal_argument(format!(
                "Failed to parse value [{value}] as only [true] or [false] are allowed."
            ))),
        })
        .transpose()
}

/// The last `name` as a whole number, like OpenSearch's `paramAsInt`.
///
/// # Errors
///
/// A 400 when the value is no Java `int`.
pub fn int(params: &[(String, String)], name: &str) -> Result<Option<i32>, OpenSearchError> {
    last(params, name)
        .map(|value| {
            value.parse().map_err(|_| {
                IndexError::illegal_argument(format!(
                    "Failed to parse int parameter [{name}] with value [{value}]"
                ))
                .with_caused_by(IndexError::number_format(value))
                .into()
            })
        })
        .transpose()
}

/// The last `name` as a whole number, like OpenSearch's `paramAsLong`.
///
/// # Errors
///
/// A 400 when the value is no Java `long`.
pub fn long(params: &[(String, String)], name: &str) -> Result<Option<i64>, OpenSearchError> {
    last(params, name)
        .map(|value| {
            value.parse().map_err(|_| {
                IndexError::illegal_argument(format!(
                    "Failed to parse long parameter [{name}] with value [{value}]"
                ))
                .with_caused_by(IndexError::number_format(value))
                .into()
            })
        })
        .transpose()
}

/// Checks the last `name` as OpenSearch's `TimeValue.parseTimeValue` does ([`units::time_value`]). [`duration`] reads
/// the accepted value.
///
/// # Errors
///
/// A 400 with OpenSearch's message when the value is not a time value.
pub fn time_value(params: &[(String, String)], name: &str) -> Result<(), OpenSearchError> {
    if let Some(value) = last(params, name) {
        units::time_value(name, value)?;
    }
    Ok(())
}

/// Rejects any parameter that is neither global nor in `allowed`, with OpenSearch's wording.
///
/// # Errors
///
/// A 400 naming every unrecognized parameter, sorted, or for an unknown state in `expand_wildcards`.
pub fn check(
    uri: &Uri,
    params: &[(String, String)],
    allowed: &[&str],
) -> Result<(), OpenSearchError> {
    let mut unknown: Vec<&str> = params
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| !GLOBAL.contains(name) && !allowed.contains(name))
        .collect();
    if unknown.is_empty() {
        return match last(params, EXPAND_WILDCARDS) {
            Some(states) => Ok(States::parse(states).map(drop)?),
            None => Ok(()),
        };
    }
    unknown.sort_unstable();
    unknown.dedup();
    let plural = if unknown.len() > 1 { "s" } else { "" };
    let known = [GLOBAL, TAKEN, allowed].concat();
    let names: Vec<String> = unknown
        .iter()
        .map(|name| match did_you_mean(name, &known).as_str() {
            "" => format!("[{name}]"),
            hint => format!("[{name}] ->{hint}"),
        })
        .collect();
    Err(OpenSearchError::illegal_argument(format!(
        "request [{}] contains unrecognized parameter{plural}: {}",
        as_sent(uri.path()),
        names.join(", ")
    )))
}

/// A time value that [`time_value`] accepted, as a duration; `None` for `-1`, which waits forever in OpenSearch and
/// here waits as long as the default.
#[must_use]
pub fn duration(value: &str) -> Option<std::time::Duration> {
    units::time_value("", value).ok().flatten()
}

/// `uri` without its parameters `names`, each written as its plain name.
#[must_use]
pub fn without(uri: &Uri, names: &[&str]) -> Option<Uri> {
    let kept: Vec<&str> = uri
        .query()?
        .split('&')
        .filter(|pair| {
            pair.split('=')
                .next()
                .is_none_or(|name| !names.contains(&name))
        })
        .collect();
    let path = uri.path();
    let rebuilt = if kept.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{}", kept.join("&"))
    };
    rebuilt.parse().ok()
}

#[cfg(test)]
mod tests;
