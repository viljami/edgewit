//! OpenSearch's `filter_path` parameter, accepted on every route: the response body keeps only the fields the
//! comma-separated paths name. A path's segments are field names, `*` matches any part of one name and `**` any number
//! of levels; a path starting with `-` removes what it names. Arrays are filtered element by element, and a body left
//! with nothing becomes `{}`, as in OpenSearch's `FilterPath`.
//!
//! The layer takes the parameter off the request, so handlers and the nodes a request is forwarded to never see it,
//! and filters the JSON response on the way out.

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Query, Request},
    http::{HeaderValue, header},
    middleware::{self, Next},
    response::Response,
};
use serde_json::{Map, Value};

use crate::{bulk::stream::is_stream, params};

/// `router` with `filter_path` applied to every response.
pub fn layer<S: Clone + Send + Sync + 'static>(router: Router<S>) -> Router<S> {
    router.layer(middleware::from_fn(filter))
}

async fn filter(mut request: Request, next: Next) -> Response {
    // Each of its answers is filtered on its own.
    if is_stream(request.uri().path()) {
        return next.run(request).await;
    }
    let query: Vec<(String, String)> =
        Query::try_from_uri(request.uri()).map_or_else(|_| Vec::new(), |Query(query)| query);
    let Some(paths) = params::last(&query, "filter_path").map(str::to_owned) else {
        return next.run(request).await;
    };
    let whole = is_source(request.uri().path());
    let pretty = params::boolean(&query, "pretty")
        .ok()
        .flatten()
        .unwrap_or(false);
    if let Some(uri) = params::without(request.uri(), &["filter_path"]) {
        *request.uri_mut() = uri;
    }
    let response = next.run(request).await;
    if whole {
        return response;
    }
    filtered(response, &paths, pretty).await
}

/// Whether `path` is `/{index}/_source/{id}`, whose answer is the document as it was sent.
fn is_source(path: &str) -> bool {
    let mut segments = path.trim_start_matches('/').split('/');
    segments.nth(1) == Some("_source") && segments.count() == 1
}

/// Whether `value` is an error, which OpenSearch never filters.
fn is_error(value: &Value) -> bool {
    value.get("error").is_some()
        && value
            .as_object()
            .is_some_and(|parts| parts.keys().all(|part| part == "error" || part == "status"))
}

/// `response` with only what `paths` keeps, when it is JSON.
pub(crate) async fn filtered(response: Response, paths: &str, pretty: bool) -> Response {
    let failed = !response.status().is_success();
    rewritten(response, pretty, |value| {
        (!(failed && is_error(value))).then(|| apply(value, paths))
    })
    .await
}

/// `response` with what `change` makes of its body when that is JSON; `None` leaves it as it is.
pub(crate) async fn rewritten(
    response: Response,
    pretty: bool,
    change: impl FnOnce(&Value) -> Option<Value>,
) -> Response {
    let json = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    if !json {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = to_bytes(body, usize::MAX).await else {
        return Response::from_parts(parts, Body::empty());
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    let Some(changed) = change(&value) else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    let text = if pretty {
        format!("{changed:#}\n")
    } else {
        changed.to_string()
    };
    parts.headers.remove(header::CONTENT_LENGTH);
    if let Ok(length) = HeaderValue::from_str(&text.len().to_string()) {
        parts.headers.insert(header::CONTENT_LENGTH, length);
    }
    Response::from_parts(parts, Body::from(text))
}

/// `value` filtered by the comma-separated `paths`: the inclusions first, then the exclusions.
#[must_use]
pub fn apply(value: &Value, paths: &str) -> Value {
    let (mut includes, mut excludes): (Vec<Vec<&str>>, Vec<Vec<&str>>) = (Vec::new(), Vec::new());
    for path in paths
        .split(',')
        .map(str::trim)
        .filter(|path| !path.is_empty())
    {
        match path.strip_prefix('-') {
            Some(path) => excludes.push(path.split('.').collect()),
            None => includes.push(path.split('.').collect()),
        }
    }
    let kept = if includes.is_empty() {
        Some(value.clone())
    } else {
        let patterns: Vec<&[&str]> = includes.iter().map(Vec::as_slice).collect();
        include(value, &patterns)
    };
    let patterns: Vec<&[&str]> = excludes.iter().map(Vec::as_slice).collect();
    kept.and_then(|value| {
        if patterns.is_empty() {
            Some(value)
        } else {
            exclude(&value, &patterns)
        }
    })
    .unwrap_or_else(|| Value::Object(Map::new()))
}

/// What the patterns left of `key`'s value: `None` when no pattern names it, `Some(empty)` when one names all of it,
/// else the patterns for its fields.
fn descend<'a>(key: &str, patterns: &[&'a [&'a str]]) -> Option<Vec<&'a [&'a str]>> {
    let mut next = Vec::new();
    let mut matched = false;
    for pattern in patterns {
        let Some((first, rest)) = pattern.split_first() else {
            continue;
        };
        if *first == "**" {
            // Zero levels: the rest applies to this key. More: `**` stays for the fields below.
            if rest.is_empty() {
                return Some(Vec::new());
            }
            if let Some(below) = descend(key, &[rest]) {
                if below.is_empty() {
                    return Some(Vec::new());
                }
                next.extend(below);
            }
            next.push(*pattern);
            matched = true;
        } else if glob(first, key) {
            if rest.is_empty() {
                return Some(Vec::new());
            }
            next.push(rest);
            matched = true;
        }
    }
    matched.then_some(next)
}

fn include(value: &Value, patterns: &[&[&str]]) -> Option<Value> {
    match value {
        Value::Object(fields) => {
            let mut kept = Map::new();
            for (key, field) in fields {
                let Some(next) = descend(key, patterns) else {
                    continue;
                };
                let field = if next.is_empty() {
                    Some(field.clone())
                } else {
                    include(field, &next)
                };
                if let Some(field) = field {
                    kept.insert(key.clone(), field);
                }
            }
            (!kept.is_empty()).then_some(Value::Object(kept))
        }
        Value::Array(items) => {
            let kept: Vec<Value> = items
                .iter()
                .filter_map(|item| include(item, patterns))
                .collect();
            (!kept.is_empty()).then_some(Value::Array(kept))
        }
        _ => None,
    }
}

fn exclude(value: &Value, patterns: &[&[&str]]) -> Option<Value> {
    match value {
        Value::Object(fields) => {
            let mut kept = Map::new();
            for (key, field) in fields {
                let field = match descend(key, patterns) {
                    Some(next) if next.is_empty() => None,
                    Some(next) => exclude(field, &next),
                    None => Some(field.clone()),
                };
                if let Some(field) = field {
                    kept.insert(key.clone(), field);
                }
            }
            (!kept.is_empty()).then_some(Value::Object(kept))
        }
        Value::Array(items) => Some(Value::Array(
            items
                .iter()
                .filter_map(|item| exclude(item, patterns))
                .collect(),
        )),
        other => Some(other.clone()),
    }
}

/// Whether `name` matches `pattern`, where `*` matches any run of characters.
fn glob(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((head, tail)) => {
            let Some(rest) = name.strip_prefix(head) else {
                return false;
            };
            (0..=rest.len())
                .filter(|at| rest.is_char_boundary(*at))
                .any(|at| glob(tail, &rest[at..]))
        }
    }
}

#[cfg(test)]
mod tests;
