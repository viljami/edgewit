//! The words of the documents in a `more_like_this` query (ADR 0249), which `_termvectors` tells.

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request as Sent,
    http::{HeaderValue, Method, StatusCode, header, request::Parts},
    response::Response,
};
use edgewit_core::{error::IndexError, search::shape_query::indexed::Place, term_vectors::Request};
use serde_json::{Map, Value, json};
use tower::ServiceExt;

use super::{CLOSED, refused_by};
use crate::{sm_jobs::encode, term_vectors::for_document};

/// The most indices in which a document that names none is looked for.
const INDICES: usize = 1000;

/// The words of the document that `request` asks for, by its index. One that names no index is looked for in those of
/// `target`, which the search runs on. As in OpenSearch, a document that is missing or that the caller may not read has none.
pub async fn read(
    reads: &Router,
    parts: &Parts,
    (place, request): (&Place, &Request),
    target: &str,
) -> Result<Result<Value, IndexError>, Response> {
    let is_one = !target.is_empty() && target != "_all" && !target.contains([',', '*']);
    let index = request.index.as_deref().or(is_one.then_some(target));
    if let Some(index) = index {
        let answer = ask(reads, parts, on(request, index)).await?;
        // An alias may stand for several.
        let is_several =
            request.index.is_none() && answer["error"]["type"] == "illegal_argument_exception";
        if !is_several {
            return Ok(words(place, &answer));
        }
    }
    let mut all = Map::new();
    for index in having(reads, parts, place, target).await? {
        match words(place, &ask(reads, parts, on(request, &index)).await?) {
            Ok(Value::Object(found)) => all.extend(found),
            other => return Ok(other),
        }
    }
    Ok(Ok(all.into()))
}

fn on(request: &Request, index: &str) -> Request {
    Request {
        index: Some(index.to_owned()),
        ..request.clone()
    }
}

/// What `answer` tells; an error only for a document that cannot be found without its `routing`, or whose index is
/// closed.
fn words(place: &Place, answer: &Value) -> Result<Value, IndexError> {
    let error = &answer["error"];
    if error["type"] == CLOSED {
        return Err(refused_by(error, &place.index));
    }
    if error["type"] == "routing_missing_exception" {
        let reason = error["reason"].as_str().unwrap_or_default();
        return Err(IndexError::illegal_argument(reason));
    }
    place.found_in(answer)
}

async fn ask(reads: &Router, parts: &Parts, request: Request) -> Result<Value, Response> {
    answered(reads, for_document(parts, &Vec::new(), &[], &request)).await
}

/// The indices of `target` that have a document with the id of `place`.
async fn having(
    reads: &Router,
    parts: &Parts,
    place: &Place,
    target: &str,
) -> Result<Vec<String>, Response> {
    let target = if target.is_empty() { "_all" } else { target };
    let targets: Vec<String> = target.split(',').map(encode).collect();
    let uri = format!("/{}/_search?ignore_unavailable=true", targets.join(","));
    let query =
        json!({"size": INDICES, "_source": false, "query": {"ids": {"values": [place.id]}}});
    let answer = answered(reads, post(parts, &uri, &query)).await?;
    let hits = answer["hits"]["hits"].as_array().into_iter().flatten();
    let mut indices: Vec<String> = hits
        .filter_map(|hit| Some(hit["_index"].as_str()?.to_owned()))
        .collect();
    indices.dedup();
    Ok(indices)
}

/// A `POST` of `body` to `uri` by the caller of `parts`.
pub fn post(parts: &Parts, uri: &str, body: &Value) -> Sent {
    let mut parts = parts.clone();
    parts.method = Method::POST;
    parts.uri = uri.parse().unwrap_or_default();
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::TRANSFER_ENCODING);
    let json = HeaderValue::from_static("application/json");
    parts.headers.insert(header::CONTENT_TYPE, json);
    Sent::from_parts(parts, Body::from(body.to_string()))
}

/// The answer to `request`; an `Err` for a caller who is not known.
pub async fn answered(reads: &Router, request: Sent) -> Result<Value, Response> {
    let answer = match reads.clone().oneshot(request).await {
        Ok(answer) => answer,
        Err(never) => match never {},
    };
    if answer.status() == StatusCode::UNAUTHORIZED {
        return Err(answer);
    }
    let body = to_bytes(answer.into_body(), usize::MAX).await;
    let body = body
        .ok()
        .and_then(|body| serde_json::from_slice(&body).ok());
    Ok(body.unwrap_or_default())
}

#[cfg(test)]
mod tests;
