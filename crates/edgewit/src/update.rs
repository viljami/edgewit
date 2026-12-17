//! `POST /{index}/_update/{id}` (spec §5): partial updates with `doc`, `upsert`, `doc_as_upsert` and `detect_noop`.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-document/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    id,
    shard::Outcome,
    update::UpdateRequest,
};

use crate::{
    active_shards::ActiveShards,
    documents::{Refresh, WRITE_PARAMS, written_response},
    indices::{blocking, reject_path},
    params, render,
};

/// Handles `POST /{index}/_update/{id}`. Reads the current document, merges `doc` into it (or inserts the upsert)
/// and writes the result as one operation; an update that changes nothing is a `noop` and takes no `_seq_no`.
///
/// # Errors
///
/// OpenSearch's errors: 400 for a bad parameter, body or merged document, 404 for a missing index or document
/// (`document_missing_exception`), 503 during recovery. `script` is a 400: Edgewit has no scripts.
#[utoipa::path(
    post,
    path = "/{index}/_update/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses(
        (status = 200, description = "Updated, or `noop` when nothing changed."),
        (status = 201, description = "Created from `upsert` or `doc_as_upsert`."),
        (status = 404, description = "No such document and no upsert."),
    )
)]
pub async fn update(
    State(engine): State<Arc<Engine>>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    params::check(&uri, &query, WRITE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let refresh = Refresh::parse(&query)?;
    let active = ActiveShards::parse(&query)?;
    let (meta, (id, written)) = blocking(move || {
        id::check(&id)?;
        let body = std::str::from_utf8(&body).map_err(|err| {
            IndexError::of(
                ErrorKind::JsonParseException,
                format!("invalid UTF-8: {err}"),
            )
        })?;
        let request = UpdateRequest::parse(body)?;
        let (mut meta, mut shard) = engine.index_for(&index, &id)?;
        let mut mapped = false;
        for document in request.doc.iter().chain(&request.upsert) {
            mapped |= engine.map_dynamic(&meta, document)?.is_some();
            if mapped {
                (meta, shard) = engine.index_for(&index, &id)?;
            }
        }
        active.wait(&meta, &shard)?;
        let written = shard.write(&id, |current| {
            request.change(&meta.mappings, &id, current, &meta.name, &meta.uuid)
        })?;
        if written.outcome != Outcome::Noop {
            refresh.apply(&shard)?;
        }
        Ok((meta, (id, written)))
    })
    .await?;
    Ok(written_response(&meta, &id, written, refresh, pretty))
}
