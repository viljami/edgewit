//! OpenSearch's `format` parameter and `Accept` header, read on every route but those of the plugins, which have
//! formats of their own: `format=yaml` and `Accept: application/yaml` answer in YAML (ADR 0419).
//!
//! The layer takes the parameter off the request, so handlers and the nodes a request is forwarded to never see it. The
//! tables of `_cat` and `_list` keep theirs, which chooses between text and JSON.

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    http::{
        HeaderMap, HeaderValue, Uri,
        header::{ACCEPT, CONTENT_LENGTH, CONTENT_TYPE},
    },
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use serde_json::Value;

use super::{last, pairs, without, yaml};
use crate::{bulk::stream::is_stream, error::OpenSearchError};

const NAME: &str = "format";
const YAML: &str = "application/yaml";

/// `router` with `format` applied to every response.
pub fn layer<S: Clone + Send + Sync + 'static>(router: Router<S>) -> Router<S> {
    router.layer(middleware::from_fn(formatted))
}

async fn formatted(mut request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let has_its_own = ["/_plugins/", "/_opendistro/"]
        .iter()
        .any(|start| path.starts_with(start));
    if has_its_own || is_stream(path) {
        return next.run(request).await;
    }
    let is_table = ["/_cat", "/_list", "/_tier/all"]
        .iter()
        .any(|start| path.starts_with(start));
    let given = last(&pairs(request.uri()), NAME).map(str::to_ascii_lowercase);
    let is_yaml = match given.as_deref() {
        Some("yaml") => true,
        Some(other @ ("cbor" | "smile")) => {
            return OpenSearchError::illegal_argument(format!(
                "Edgewit supports format [json] and [yaml], got [{other}]"
            ))
            .into_response();
        }
        Some(_) => false,
        None => asks_for_yaml(request.headers()),
    };
    if is_yaml || (given.is_some() && !is_table) {
        *request.uri_mut() = asked(request.uri(), is_table);
    }
    let response = next.run(request).await;
    if is_yaml {
        in_yaml(response).await
    } else {
        response
    }
}

/// Whether the `Accept` header names YAML and nothing else, as OpenSearch reads it.
fn asks_for_yaml(headers: &HeaderMap) -> bool {
    headers
        .get(ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case(YAML))
}

/// `uri` without `format`, or for the table `is_table` with JSON, which becomes YAML afterwards.
fn asked(uri: &Uri, is_table: bool) -> Uri {
    let bare = without(uri, &[NAME]).unwrap_or_else(|| uri.clone());
    if !is_table {
        return bare;
    }
    let and = if bare.query().is_some() { '&' } else { '?' };
    format!("{bare}{and}{NAME}=json").parse().unwrap_or(bare)
}

/// `response` in YAML, where its body is JSON.
async fn in_yaml(response: Response) -> Response {
    let is_json = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    if !is_json {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = to_bytes(body, usize::MAX).await else {
        return Response::from_parts(parts, Body::empty());
    };
    let text = match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => yaml::document(&value),
        // Nothing, as in the answer to a HEAD.
        Err(_) if bytes.is_empty() => String::new(),
        Err(_) => return Response::from_parts(parts, Body::from(bytes)),
    };
    parts
        .headers
        .insert(CONTENT_TYPE, HeaderValue::from_static(YAML));
    parts.headers.remove(CONTENT_LENGTH);
    if !text.is_empty() {
        parts
            .headers
            .insert(CONTENT_LENGTH, HeaderValue::from(text.len()));
    }
    Response::from_parts(parts, Body::from(text))
}

#[cfg(test)]
mod tests;
