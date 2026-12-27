//! OpenSearch's `error_trace` parameter, accepted on every route: each error says its `stack_trace` (ADR 0258). Edgewit
//! has no Java stack, so the text is the first line of OpenSearch's: where the error is, its class and its causes.
//!
//! The layer takes the parameter off the request, so handlers and the nodes a request is forwarded to never see it.

use axum::{
    Router,
    extract::{Query, Request},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::error::java_name;
use serde_json::{Map, Value};

use crate::{bulk::stream::is_stream, filter_path::rewritten, params};

const NAME: &str = "error_trace";

/// The error types whose class names start with `OpenSearch`, which OpenSearch leaves out of the type.
const PREFIXED: &[&str] = &[
    "parse_exception",
    "rejected_execution_exception",
    "security_exception",
    "status_exception",
];

/// `router` with `error_trace` applied to every response.
pub fn layer<S: Clone + Send + Sync + 'static>(router: Router<S>) -> Router<S> {
    router.layer(middleware::from_fn(trace))
}

async fn trace(mut request: Request, next: Next) -> Response {
    // Each of its answers is traced on its own.
    if is_stream(request.uri().path()) {
        return next.run(request).await;
    }
    let query: Vec<(String, String)> =
        Query::try_from_uri(request.uri()).map_or_else(|_| Vec::new(), |Query(query)| query);
    let traced = match params::boolean(&query, NAME) {
        Ok(None) => return next.run(request).await,
        Ok(Some(traced)) => traced,
        Err(refused) => return refused.into_response(),
    };
    let pretty = params::boolean(&query, "pretty").ok().flatten() == Some(true);
    if let Some(uri) = params::without(request.uri(), &[NAME]) {
        *request.uri_mut() = uri;
    }
    let response = next.run(request).await;
    if !traced {
        return response;
    }
    rewritten(response, pretty, |value| {
        let mut value = value.clone();
        add(&mut value).then_some(value)
    })
    .await
}

/// Adds the `stack_trace` of each error below an `error` in `value`, and says whether there is one.
#[must_use]
pub fn add(value: &mut Value) -> bool {
    match value {
        Value::Object(parts) => {
            let mut found = false;
            for (name, part) in parts {
                found |= if name == "error" && part.is_object() {
                    describe(part);
                    true
                } else if name == "_source" {
                    false
                } else {
                    add(part)
                };
            }
            found
        }
        Value::Array(items) => items
            .iter_mut()
            .fold(false, |found, item| add(item) | found),
        _ => false,
    }
}

/// Adds the `stack_trace` of `error` and of the errors in it.
fn describe(error: &mut Value) {
    match error {
        Value::Object(parts) => {
            if let Some(line) = line(parts) {
                parts.insert("stack_trace".to_owned(), line.into());
            }
            parts.values_mut().for_each(describe);
        }
        Value::Array(items) => items.iter_mut().for_each(describe),
        _ => {}
    }
}

/// `[index/uuid][[index][shard]] Class[reason]; nested: Class[reason];`, or `None` for what is no error.
pub(crate) fn line(error: &Map<String, Value>) -> Option<String> {
    let text = |name: &str| error.get(name).and_then(Value::as_str);
    let mut line = match (text("index"), text("index_uuid"), text("shard")) {
        (Some(index), Some(uuid), Some(shard)) => format!("[{index}/{uuid}][[{index}][{shard}]] "),
        (Some(index), Some("_na_") | None, _) => format!("[{index}] "),
        (Some(index), Some(uuid), None) => format!("[{index}/{uuid}] "),
        (None, ..) => String::new(),
    };
    line.push_str(&class(error)?);
    let mut cause = error.get("caused_by");
    while let Some(Value::Object(parts)) = cause {
        let Some(class) = class(parts) else { break };
        line.push_str("; nested: ");
        line.push_str(&class);
        cause = parts.get("caused_by");
    }
    if error.contains_key("caused_by") {
        line.push(';');
    }
    Some(line)
}

/// `Class[reason]`.
fn class(error: &Map<String, Value>) -> Option<String> {
    let kind = error.get("type")?.as_str()?;
    let reason = error.get("reason")?.as_str()?;
    let prefix = if PREFIXED.contains(&kind) {
        "OpenSearch"
    } else {
        ""
    };
    Some(format!("{prefix}{}[{reason}]", java_name(kind)))
}

#[cfg(test)]
mod tests;
