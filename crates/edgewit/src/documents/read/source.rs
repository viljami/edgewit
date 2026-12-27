//! `GET` and `HEAD /{index}/_source/{id}`: a document as it was sent, without the fields around it.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/get-documents/>

use std::sync::Arc;

use axum::{
    Extension,
    extract::{Path, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
};
use serde_json::Value;

use super::{Params, Read, exists, lookup};
use crate::{
    error::OpenSearchError,
    indices::reject_path,
    params, render,
    security::{Caller, restrictions::Reader},
};

/// The parameters besides the global ones.
const PARAMS: &[&str] = &[
    "_source",
    "_source_excludes",
    "_source_includes",
    "preference",
    "realtime",
    "refresh",
    "routing",
];

/// Handles `GET /{index}/_source/{id}`.
///
/// # Errors
///
/// 400 for a bad parameter, 404 for a missing index or document, 503 during recovery.
#[utoipa::path(
    get,
    path = "/{index}/_source/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 200, description = "The document as it was sent."), (status = 404, description = "No such document."))
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    caller: Option<Extension<Caller>>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    axum::extract::Query(query): Params,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    let pretty = render::is_pretty(&query)?;
    let read = parse(&uri, &query)?;
    let filter = read.shown.filter();
    let reader = Reader::new(caller.as_deref());
    let (name, id, found) = lookup(engine, reader, (index, id), read).await?;
    let Some(doc) = found else {
        let missing = format!("Document not found [{name}]/[{id}]");
        return Err(OpenSearchError::from(IndexError::of(
            ErrorKind::ResourceNotFoundException,
            missing,
        ))
        .into());
    };
    let Some(source) = doc.source else {
        let missing = format!("Source not found [{name}]/[{id}]");
        return Err(OpenSearchError::from(IndexError::of(
            ErrorKind::ResourceNotFoundException,
            missing,
        ))
        .into());
    };
    let source = Value::Object(filter.apply(source));
    Ok(render::json(&source, pretty))
}

/// Handles `HEAD /{index}/_source/{id}`: 200 when the document exists, 404 when not; never a body.
///
/// # Errors
///
/// The statuses of `GET`, without a body.
#[utoipa::path(
    head,
    path = "/{index}/_source/{id}",
    params(("index" = String, Path, description = "The index."), ("id" = String, Path, description = "The document id.")),
    responses((status = 200, description = "The document exists."), (status = 404, description = "No such document or index."))
)]
pub async fn head(
    State(engine): State<Arc<Engine>>,
    caller: Option<Extension<Caller>>,
    path: Path<(String, String)>,
    uri: Uri,
    axum::extract::Query(query): Params,
) -> Result<Response, Response> {
    let read = parse(&uri, &query);
    exists(engine, caller, path, (&uri, &query), read, |doc| {
        doc.source.is_some()
    })
    .await
}

fn parse(uri: &Uri, query: &[(String, String)]) -> Result<Read, OpenSearchError> {
    params::check(uri, query, PARAMS)?;
    let read = Read::parse(query)?;
    if read.shown.filter().enabled {
        return Ok(read);
    }
    Err(IndexError::validation("fetching source can not be disabled").into())
}
