//! `GET` and `HEAD /{index}/_doc/{id}`: real-time reads of one document (spec §3 D6). Under document-level security,
//! a document the user may not read is not found, and one that has to match the role's query is found once it is
//! refreshed, as a search finds it; under field-level security its `_source` lacks the hidden fields (ADR 0040).
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/get-documents/>

use std::sync::Arc;

use axum::{
    Extension,
    extract::{Path, Query, State},
    http::{Method, StatusCode, Uri},
    response::Response,
};
use edgewit_core::engine::Engine;
use serde_json::{Map, Value, json};

use super::with_status;
use crate::{
    error::OpenSearchError,
    indices::{blocking, bodiless, reject_path},
    params, render,
    security::{Caller, restrictions::Reader},
};

/// Handles `GET /{index}/_doc/{id}`: real-time (spec §3 D6), so it sees every acknowledged write.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing index, 503 during recovery.
#[utoipa::path(
    get,
    path = "/{index}/_doc/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 200, description = "The document."), (status = 404, description = "No such document."))
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    caller: Option<Extension<Caller>>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    params::check(&uri, &query, READ_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let reader = Reader::new(caller.as_deref());
    let routing = routing(&query);
    let (name, id, found) = lookup(engine, reader, (index, id), routing).await?;
    let Some(Doc {
        version,
        seq_no,
        primary_term,
        routing,
        ignored,
        source,
    }) = found
    else {
        let body = json!({"_index": name, "_id": id, "found": false});
        return Ok(with_status(
            render::json(&body, pretty),
            StatusCode::NOT_FOUND,
        ));
    };
    let mut body = json!({
        "_index": name,
        "_id": id,
        "_version": version,
        "_seq_no": seq_no,
        "_primary_term": primary_term,
    });
    if let Some(routing) = routing {
        body["_routing"] = routing.into();
    }
    if !ignored.is_empty() {
        body["_ignored"] = ignored.into();
    }
    body["found"] = true.into();
    body["_source"] = source;
    Ok(render::json(&body, pretty))
}

/// Handles `HEAD /{index}/_doc/{id}`: 200 when the document exists, 404 when not; never a body.
///
/// # Errors
///
/// The statuses of `GET`, without a body.
#[utoipa::path(
    head,
    path = "/{index}/_doc/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 200, description = "The document exists."), (status = 404, description = "No such document or index."))
)]
pub async fn head(
    State(engine): State<Arc<Engine>>,
    caller: Option<Extension<Caller>>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    if reject_path(&Method::HEAD, uri.path(), &index).is_err()
        || params::check(&uri, &query, READ_PARAMS).is_err()
        || render::is_pretty(&query).is_err()
    {
        return Err(bodiless(StatusCode::BAD_REQUEST, "application/json"));
    }
    let reader = Reader::new(caller.as_deref());
    match lookup(engine, reader, (index, id), routing(&query)).await {
        Ok((_, _, Some(_))) => Ok(bodiless(StatusCode::OK, "application/json; charset=UTF-8")),
        Ok((_, _, None)) => Err(bodiless(
            StatusCode::NOT_FOUND,
            "application/json; charset=UTF-8",
        )),
        Err(error) => Err(bodiless(error.status(), "application/json")),
    }
}

/// The parameters of a single-document read besides the global ones: the custom `routing` (ADR 0097).
const READ_PARAMS: &[&str] = &["routing"];

/// The request's custom `routing`; an empty one is none, as in OpenSearch.
pub(crate) fn routing(query: &[(String, String)]) -> Option<String> {
    params::last(query, "routing")
        .filter(|routing| !routing.is_empty())
        .map(str::to_owned)
}

/// A document found, as a read shows it.
struct Doc {
    version: u64,
    seq_no: u64,
    primary_term: u64,
    /// The custom `routing` it was indexed with.
    routing: Option<String>,
    /// The fields with values that did not fit them.
    ignored: Vec<String>,
    source: Value,
}

/// The index name, the id, and the document when it exists.
type Found = (String, String, Option<Doc>);

async fn lookup(
    engine: Arc<Engine>,
    reader: Reader,
    (index, id): (String, String),
    routing: Option<String>,
) -> Result<Found, OpenSearchError> {
    blocking(move || {
        let (meta, shard) = engine.read_index_routed(&index, &id, routing.as_deref())?;
        let found = match shard.get_shown(&id)? {
            Some((doc, ignored)) => {
                let ignored = reader.fields(&meta, ignored)?;
                let source: Map<String, Value> =
                    serde_json::from_str(&doc.source).map_err(std::io::Error::other)?;
                reader
                    .document(&meta, &shard, &id, source)?
                    .map(|source| Doc {
                        version: doc.version,
                        seq_no: doc.seq_no,
                        primary_term: shard.primary_term(),
                        routing: doc.routing,
                        ignored,
                        source: Value::Object(source),
                    })
            }
            None => None,
        };
        Ok((meta.name, id, found))
    })
    .await
}
