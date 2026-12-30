//! `source` and `source_content_type`: the body of a request in its URL, for clients that cannot send one with a `GET`
//! (ADR 0260). Before anything reads the body, users and roles included.
//! <https://docs.opensearch.org/3.10/api-reference/common-parameters/>

use axum::{
    Router,
    body::{Body, HttpBody as _},
    extract::{Query, Request},
    http::{HeaderValue, Method, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::error::{ErrorKind, IndexError};

use crate::{error::OpenSearchError, params};

const SOURCE: &str = "source";
const CONTENT_TYPE: &str = "source_content_type";

/// `router` behind this module.
pub fn layer(router: Router) -> Router {
    Router::new()
        .fallback_service(router)
        .layer(middleware::from_fn(run))
}

async fn run(mut request: Request, next: Next) -> Response {
    if request.body().is_end_stream() && reads(request.method(), request.uri().path()) {
        match given(request.uri()) {
            Ok(None) => {}
            Ok(Some((source, content_type))) => {
                if let Some(uri) = params::without(request.uri(), &[SOURCE, CONTENT_TYPE]) {
                    *request.uri_mut() = uri;
                }
                let headers = request.headers_mut();
                headers.insert(header::CONTENT_TYPE, content_type);
                headers.insert(header::CONTENT_LENGTH, source.len().into());
                *request.body_mut() = Body::from(source);
            }
            Err(refused) => return OpenSearchError::from(refused).into_response(),
        }
    }
    next.run(request).await
}

/// Whether OpenSearch reads the body of this request from its URL too. The others refuse the parameter, or say that they
/// need a body.
fn reads(method: &Method, path: &str) -> bool {
    let path = path.trim_matches('/');
    let segments: Vec<&str> = path.split('/').collect();
    let api = match segments.as_slice() {
        [index, rest @ ..] if !index.starts_with('_') => rest,
        all => all,
    };
    let writes = method == Method::PUT;
    let deletes = method == Method::DELETE;
    match api {
        ["_search" | "_ingest", "pipeline", name] if *name != "_simulate" => writes,
        ["_search", "scroll", ..] => !writes,
        ["_search", "point_in_time"] => deletes,
        [name] => READING.contains(name) && !writes && !deletes,
        ["_search" | "_msearch", "template"]
        | ["_render", "template", ..]
        | ["_validate", "query"]
        | ["_ingest", "pipeline", .., "_simulate"]
        | ["_explain" | "_termvectors", _]
        | ["_plugins", "_asynchronous_search"]
        | ["_cluster", "allocation", "explain"]
        | ["_scripts", "painless", "_execute"] => !writes && !deletes,
        _ => false,
    }
}

const READING: &[&str] = &[
    "_analyze",
    "_count",
    "_delete_by_query",
    "_field_caps",
    "_mget",
    "_msearch",
    "_mtermvectors",
    "_search",
    "_termvectors",
    "_update_by_query",
];

/// The body in `uri` and what it is, or `None` without one.
fn given(uri: &Uri) -> Result<Option<(String, HeaderValue)>, IndexError> {
    let Ok(Query(mut query)) = Query::<Vec<(String, String)>>::try_from_uri(uri) else {
        return Ok(None);
    };
    let kind = params::last(&query, CONTENT_TYPE).map(str::to_owned);
    let Some(at) = query.iter().rposition(|(name, _)| name == SOURCE) else {
        return Ok(None);
    };
    let wrong = |reason: String| IndexError::of(ErrorKind::IllegalStateException, reason);
    let Some(kind) = kind else {
        let reason = "source and source_content_type parameters are required";
        return Err(wrong(reason.to_owned()));
    };
    let invalid = || IndexError::illegal_argument(format!("invalid Content-Type header [{kind}]"));
    let value = HeaderValue::from_str(&kind).map_err(|_| invalid())?;
    if !kind.contains('/') {
        return Err(invalid());
    }
    if !TYPES.contains(&kind.to_lowercase().as_str()) {
        let reason = format!("Unknown value for source_content_type [{kind}]");
        return Err(wrong(reason));
    }
    Ok(Some((query.swap_remove(at).1, value)))
}

/// What OpenSearch reads. Edgewit takes each for JSON, as in a body.
const TYPES: &[&str] = &[
    "application/json",
    "application/x-ndjson",
    "application/yaml",
    "application/smile",
    "application/cbor",
];

#[cfg(test)]
mod tests;
