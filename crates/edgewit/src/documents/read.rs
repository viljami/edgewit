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
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let reader = Reader::new(caller.as_deref());
    let (name, id, found) = lookup(engine, reader, index, id).await?;
    let Some((version, seq_no, source)) = found else {
        let body = json!({"_index": name, "_id": id, "found": false});
        return Ok(with_status(
            render::json(&body, pretty),
            StatusCode::NOT_FOUND,
        ));
    };
    let body = json!({
        "_index": name,
        "_id": id,
        "_version": version,
        "_seq_no": seq_no,
        "_primary_term": 1,
        "found": true,
        "_source": source,
    });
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
        || params::check(&uri, &query, &[]).is_err()
        || render::is_pretty(&query).is_err()
    {
        return Err(bodiless(StatusCode::BAD_REQUEST, "application/json"));
    }
    let reader = Reader::new(caller.as_deref());
    match lookup(engine, reader, index, id).await {
        Ok((_, _, Some(_))) => Ok(bodiless(StatusCode::OK, "application/json; charset=UTF-8")),
        Ok((_, _, None)) => Err(bodiless(
            StatusCode::NOT_FOUND,
            "application/json; charset=UTF-8",
        )),
        Err(error) => Err(bodiless(error.status(), "application/json")),
    }
}

/// The index name, the id, and the document's version, `seq_no` and source when it exists.
type Found = (String, String, Option<(u64, u64, Value)>);

async fn lookup(
    engine: Arc<Engine>,
    reader: Reader,
    index: String,
    id: String,
) -> Result<Found, OpenSearchError> {
    blocking(move || {
        let (meta, shard) = engine.read_index_for(&index, &id)?;
        let found = match shard.get(&id)? {
            Some(doc) => {
                let source: Map<String, Value> =
                    serde_json::from_str(&doc.source).map_err(std::io::Error::other)?;
                reader
                    .document(&meta, &shard, &id, source)?
                    .map(|source| (doc.version, doc.seq_no, Value::Object(source)))
            }
            None => None,
        };
        Ok((meta.name, id, found))
    })
    .await
}
