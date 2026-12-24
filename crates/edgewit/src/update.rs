//! `POST /{index}/_update/{id}` (spec §5): partial updates with `doc`, `upsert`, `doc_as_upsert` and `detect_noop`.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-document/>

use edgewit_core::settings::Level;
use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{
    alias::routing::of_document,
    data_stream::{Op, check_write},
    document::{Routed, Rules},
    engine::Engine,
    error::{ErrorKind, IndexError},
    id,
    search::source::SourceFilter,
    shard::{Outcome, Write},
    store::StoredDoc,
    update::UpdateRequest,
};
use serde_json::{Value, json};

use crate::{
    active_shards::ActiveShards,
    auto_create::AutoCreate,
    documents::{Refresh, WRITE_PARAMS, if_match, written_response},
    error::OpenSearchError,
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
    State(auto_create): State<AutoCreate>,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    let accepted = [
        WRITE_PARAMS,
        SOURCE_PARAMS,
        if_match::PARAMS,
        &[if_match::RETRY],
    ]
    .concat();
    params::check(&uri, &query, &accepted)?;
    let pretty = render::is_pretty(&query)?;
    let wants_source = SOURCE_PARAMS
        .iter()
        .any(|name| params::last(&query, name).is_some());
    let filter = crate::documents::wanted::url_source(&query).map_err(OpenSearchError::from)?;
    let condition = if_match::parse(&query)?;
    let retries = if_match::retries(&query)?;
    let refresh = Refresh::parse(&query)?;
    let active = ActiveShards::parse(&query)?;
    let routing = crate::documents::read::routing(&query);
    let (meta, written) = blocking(move || {
        id::check(&id)?;
        let body = std::str::from_utf8(&body).map_err(|err| {
            IndexError::of(
                ErrorKind::JsonParseException,
                format!("invalid UTF-8: {err}"),
            )
        })?;
        let request = UpdateRequest::parse_with(body, condition, retries)?;
        auto_create.ensure_for_update(&engine, &index)?;
        let (mut meta, mut shard) = engine.index_routed(&index, &id, routing.as_deref())?;
        check_write(&meta, &index, Op::Change)?;
        meta.settings.allow(&meta.name, Level::Write)?;
        meta.settings.followed(&meta.name)?;
        let mut mapped = false;
        for document in request.doc.iter().chain(&request.upsert) {
            mapped |= engine
                .map_dynamic(&meta, &id, Routed::Part, document)?
                .is_some();
            if mapped {
                (meta, shard) = engine.index_routed(&index, &id, routing.as_deref())?;
            }
        }
        active.wait(&meta, &shard)?;
        let routing = of_document(&meta, &index, routing.as_deref())?;
        let rules = Rules::of(&meta).routed_by(routing.as_deref());
        let change = |current: Option<&StoredDoc>| {
            request.change(&rules, &id, current, &meta.name, &meta.uuid)
        };
        let guarded = request
            .if_match
            .guard(&meta, &id, shard.primary_term(), Box::new(change));
        let write = Write::new(id.clone(), guarded).routed(routing.clone());
        let written = shard.write_one(write.keeping_routing())?;
        if written.outcome != Outcome::Noop {
            refresh.apply(&shard)?;
        }
        let get = if wants_source {
            shard
                .get(&id)?
                .map(|doc| get_part(&doc, written.primary_term, &filter))
        } else {
            None
        };
        Ok((meta, ((id, routing), written, get)))
    })
    .await?;
    let ((id, routing), written, get) = written;
    let document = (id.as_str(), routing.as_deref());
    Ok(written_response(
        &meta, document, written, refresh, pretty, get,
    ))
}

/// The `_source` parameters of `_update`.
const SOURCE_PARAMS: &[&str] = &["_source", "_source_includes", "_source_excludes"];

/// The `get` part of an `_update` response: the written document's `_seq_no`, `_primary_term` and filtered
/// `_source`.
fn get_part(doc: &StoredDoc, primary_term: u64, filter: &SourceFilter) -> Value {
    let mut get = json!({"_seq_no": doc.seq_no, "_primary_term": primary_term, "found": true});
    if filter.enabled {
        let source = match serde_json::from_str::<Value>(&doc.source) {
            Ok(Value::Object(object)) => Value::Object(filter.apply(object)),
            Ok(other) => other,
            Err(_) => Value::Null,
        };
        get["_source"] = source;
    }
    get
}
