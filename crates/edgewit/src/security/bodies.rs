//! Requests that name indices in their body (ADR 0032), checked item by item as OpenSearch checks the sub-requests
//! they make:
//!
//! - `_bulk`: each operation needs `indices:data/write/bulk[s]` on its index (and `indices:admin/create` when the index
//!   does not exist); `_mget`: each document `indices:data/read/mget[shard]`; `_msearch`: each search
//!   `indices:data/read/search`. A denied item is taken out of the body before the request runs, and its 403
//!   `security_exception` is put back in the answer at its place, so the allowed items run as they would have.
//! - A document that an ingest pipeline moves to another index is checked again there ([`allow_write`]).
//! - `_reindex`, `POST /_aliases`, `PUT /{index}/_alias/{name}` with its other forms and `_plugins/_sql` are one request each: a denied index refuses all of it.
//!
//! The body is read whole first, which a `_bulk` otherwise streams (ADR 0007): with security on, a `_bulk` holds up to
//! `limits.max_body_bytes` in memory. A body this module cannot read is passed on unchanged only where the endpoint
//! refuses all of it before running anything; otherwise it is refused here.

pub(super) mod items;
mod whole;

use std::collections::BTreeSet;

use axum::{
    body::{Body as HttpBody, Bytes, to_bytes},
    extract::Request,
    http::{StatusCode, Uri, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use edgewit_core::{
    catalog::Catalog,
    error::{ErrorKind, IndexError},
};
use edgewit_security::{Subject, action::Body};
use serde_json::Value;

use super::{Layer, forbidden, indices, no_permissions};
use crate::{error::OpenSearchError, render};

/// Checks the items of `request`'s body and runs what is allowed.
pub async fn check(
    layer: &Layer,
    subject: &Subject,
    body: &Body,
    request: Request,
    next: Next,
) -> Response {
    let (parts, http_body) = request.into_parts();
    let Ok(bytes) = to_bytes(http_body, usize::MAX).await else {
        return OpenSearchError::too_large().into_response();
    };
    match body {
        Body::Bulk { default_index } => {
            items::bulk(layer, subject, default_index.clone(), parts, bytes, next).await
        }
        Body::Mget { default_index } => {
            items::mget(layer, subject, default_index.as_deref(), parts, bytes, next).await
        }
        Body::Msearch { default_index } => {
            items::msearch(layer, subject, default_index.as_deref(), parts, bytes, next).await
        }
        Body::Reindex => whole::reindex(layer, subject, parts, bytes, next).await,
        Body::Aliases => whole::aliases(layer, subject, parts, bytes, next).await,
        Body::DataStreams => whole::data_streams(layer, subject, parts, bytes, next).await,
        Body::Alias { index, name } => {
            let named = (index.as_deref(), name.as_deref());
            whole::alias(layer, subject, named, parts, bytes, next).await
        }
        Body::Sql => whole::sql(layer, subject, parts, bytes, next).await,
        Body::Ppl => whole::ppl(layer, subject, parts, bytes, next).await,
    }
}

/// The actions `subject` lacks for `action` on `expression` (`creates`: a write that may create the index). A refusal
/// is recorded as `MISSING_PRIVILEGES` (ADR 0076).
fn missing(
    layer: &Layer,
    subject: &Subject,
    action: &'static str,
    expression: &str,
    creates: bool,
) -> Vec<&'static str> {
    let lacking = indices::missing(
        layer.engine.catalog(),
        &subject.privileges,
        action,
        expression,
        creates,
    );
    if !lacking.is_empty() {
        super::audit::missing_privileges(action, expression);
    }
    lacking
}

/// Refuses `subject` a write to `index` that it has no permission for.
///
/// # Errors
///
/// OpenSearch's `security_exception`, a 403.
pub fn allow_write(catalog: &Catalog, subject: &Subject, index: &str) -> Result<(), IndexError> {
    allow(catalog, subject, (items::BULK_ITEM, true), index)?;
    super::restrictions::refuse_write(catalog, subject, index, "IndexRequest")
}

/// Refuses `subject` the `action` on a point in time over `indices` when it may not run it on one of them: the request
/// does not name them, so the layer lets it pass ([`names_pit`]).
///
/// # Errors
///
/// OpenSearch's `security_exception`, a 403.
pub fn allow_on<'a>(
    catalog: &Catalog,
    subject: &Subject,
    action: &'static str,
    indices: impl IntoIterator<Item = &'a str>,
) -> Result<(), IndexError> {
    indices
        .into_iter()
        .try_for_each(|index| allow(catalog, subject, (action, false), index))
}

fn allow(
    catalog: &Catalog,
    subject: &Subject,
    (action, creates): (&'static str, bool),
    index: &str,
) -> Result<(), IndexError> {
    let lacking = indices::missing(catalog, &subject.privileges, action, index, creates);
    if lacking.is_empty() {
        return Ok(());
    }
    super::audit::missing_privileges(action, index);
    Err(IndexError::of(
        ErrorKind::SecurityException,
        no_permissions(&lacking, &subject.user),
    ))
}

/// Whether `request`, which needs `action`, searches a point in time or frees or shows some by their ids. What it needs then
/// depends on their indices, which only its handler knows and checks ([`allow_on`]).
pub async fn names_pit(request: Request, action: &str) -> (Request, bool) {
    let path = request.uri().path();
    if action == super::DELETE_PIT {
        let by_id = path == crate::search::pit::PATH;
        return (request, by_id);
    }
    if action == super::PIT_SEGMENTS {
        let by_id = path == crate::cat::pit_segments::PATH;
        return (request, by_id);
    }
    if action != super::SEARCH || !matches!(path, "/_search" | "/_plugins/_asynchronous_search") {
        return (request, false);
    }
    let (parts, body) = request.into_parts();
    // A body that cannot be read is no point in time's; the search is then refused.
    let body = to_bytes(body, usize::MAX).await.unwrap_or_default();
    // As the search itself reads it.
    let of_pit = matches!(crate::search::pit::take(&body), Ok(Some(_)));
    (Request::from_parts(parts, HttpBody::from(body)), of_pit)
}

/// The 403 body of a denied item.
fn denied(subject: &Subject, actions: &[&str]) -> Value {
    let actions: BTreeSet<&str> = actions.iter().copied().collect();
    forbidden(actions, &subject.user).body()
}

/// Runs the request again with `body`.
async fn run(parts: Parts, body: impl Into<Bytes>, next: Next) -> Response {
    next.run(Request::from_parts(parts, HttpBody::from(body.into())))
        .await
}

/// Runs the request with `body`, then puts `denied` items (by position) back into the answer's `field` array. An
/// answer that is not a 200 with that array is returned as it is.
async fn run_and_merge(
    parts: Parts,
    body: Vec<u8>,
    next: Next,
    field: &str,
    denied: Vec<(usize, Value)>,
    on_merge: impl FnOnce(&mut Value),
) -> Response {
    let pretty = is_pretty(&parts.uri);
    let response = run(parts, body, next).await;
    if response.status() != StatusCode::OK {
        return response;
    }
    let (head, answer) = response.into_parts();
    let Ok(bytes) = to_bytes(answer, usize::MAX).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) else {
        return Response::from_parts(head, HttpBody::from(bytes));
    };
    if let Some(items) = value.get_mut(field).and_then(Value::as_array_mut) {
        for (position, item) in denied {
            let at = position.min(items.len());
            items.insert(at, item);
        }
    }
    on_merge(&mut value);
    render::json(&value, pretty)
}

/// Whether the query asks for `pretty` output.
fn is_pretty(uri: &Uri) -> bool {
    uri.query().is_some_and(|query| {
        query.split('&').any(|pair| match pair.split_once('=') {
            Some(("pretty", value)) => value != "false",
            None => pair == "pretty",
            Some(_) => false,
        })
    })
}
