//! `POST /{index}/_update/{id}` (spec §5): partial updates with `doc` or a `script`, `upsert`, `scripted_upsert`,
//! `doc_as_upsert` and `detect_noop`.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-document/>

use edgewit_core::settings::Level;
use std::sync::Arc;

use crate::{
    active_shards::ActiveShards,
    auto_create::AutoCreate,
    documents::{Refresh, WRITE_PARAMS, dropped, if_match, nothing, wanted, written_response},
    error::OpenSearchError,
    indices::{blocking, reject_path},
    ingest::{Ingest, again::runs_for},
    params, render,
    workload::busy,
};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{
    alias::routing::of_document,
    catalog::IndexMeta,
    data_stream::{Op, check_write},
    document::{Routed, Rules},
    engine::Engine,
    error::{ErrorKind, IndexError},
    id,
    if_version::NOT_INTERNAL,
    shard::{Outcome, Shard, Write, Written},
    store::StoredDoc,
    update::{Given, Seen, UpdateRequest},
};
use serde_json::Value;

mod pipelines;

use pipelines::Update;

/// Handles `POST /{index}/_update/{id}`. Reads the current document, merges `doc` into it or runs the script on it (or inserts the upsert)
/// and writes the result as one operation; an update that changes nothing is a `noop` and takes no `_seq_no`.
///
/// # Errors
///
/// OpenSearch's errors: 400 for a bad parameter, body or merged document, and for a script that fails, 404 for a missing index or document
/// (`document_missing_exception`), 503 during recovery.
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
    ingest: Ingest,
    Path((index, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    let accepted = [
        WRITE_PARAMS,
        &wanted::SOURCE,
        if_match::PARAMS,
        &[if_match::RETRY, if_match::REQUIRE_ALIAS],
    ]
    .concat();
    params::check(&uri, &query, &accepted)?;
    let pretty = render::is_pretty(&query)?;
    let source = wanted::given_source(&query).map_err(OpenSearchError::from)?;
    let condition = if_match::parse(&query)?;
    let versioned = ["version", "version_type"].map(|name| params::last(&query, name).is_some());
    if versioned.contains(&true) {
        return Err(OpenSearchError::from(IndexError::validation(NOT_INTERNAL)).into());
    }
    let retries = if_match::retries(&query)?;
    let refresh = Refresh::parse(&query)?;
    let active = ActiveShards::parse(&query)?;
    let routing = crate::documents::read::routing(&query);
    let updated = blocking(move || {
        id::check(&id)?;
        let mut request = UpdateRequest::parse_with(
            text(&body)?,
            Given {
                if_match: condition,
                retry_on_conflict: retries,
                source,
            },
        )?;
        request.find_script(engine.scripts())?;
        let seen = Seen::by(&request);
        condition.check_alias(engine.catalog(), &index)?;
        auto_create.ensure_for_update(&engine, &index)?;
        let (mut meta, mut shard) = engine.index_routed(&index, &id, routing.as_deref())?;
        check_write(&meta, &index, Op::Change)?;
        meta.settings.allow_client(&meta.name, Level::Write)?;
        engine.catalog().check_mutable([&meta.name])?;
        meta.settings.followed(&meta.name)?;
        busy::refuse_write()?;
        let has_pipelines = runs_for(&engine, &index, None);
        if has_pipelines || request.script.is_some() {
            active.wait(&meta, &shard)?;
            let routing = of_document(&meta, &index, routing.as_deref())?;
            let update = Update {
                engine: &engine,
                ingest: &ingest,
                request: &request,
                index: &index,
                id: &id,
                routing: routing.as_deref(),
                has_pipelines,
                seen: seen.as_ref(),
            };
            let Some(written) = update.write(meta.clone(), Arc::clone(&shard))? else {
                return Ok(Updated::Dropped(dropped(&index, &id)));
            };
            return done(meta, &shard, ((id, routing), written, seen), refresh);
        }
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
            let change = request.change(&rules, &id, current, &meta.name, &meta.uuid)?;
            if let Some(seen) = &seen {
                seen.keep(&change, current);
            }
            Ok(change)
        };
        let guarded = request
            .if_match
            .guard(&meta, &id, shard.primary_term(), Box::new(change));
        let write = Write::new(id.clone(), guarded).routed(routing.clone());
        let written = shard.write_one(write.updating())?;
        done(meta, &shard, ((id, routing), written, seen), refresh)
    })
    .await?;
    Ok(match updated {
        Updated::Dropped(answer) => render::json(&answer, pretty),
        Updated::Written(meta, (id, _), written, _) if written.is_of_nothing() => {
            render::json(&nothing(&meta.name, &id), pretty)
        }
        Updated::Written(meta, (id, routing), written, get) => {
            let document = (id.as_str(), routing.as_deref());
            written_response(&meta, document, written, refresh, pretty, get)
        }
    })
}

fn text(body: &[u8]) -> Result<&str, IndexError> {
    std::str::from_utf8(body).map_err(|err| {
        let reason = format!("invalid UTF-8: {err}");
        IndexError::of(ErrorKind::JsonParseException, reason)
    })
}

/// What became of an update.
enum Updated {
    /// Its document has this id and custom routing, and is shown so when asked for.
    Written(
        Box<IndexMeta>,
        (String, Option<String>),
        Written,
        Option<Value>,
    ),
    /// An ingest pipeline dropped its document: the answer.
    Dropped(Value),
}

/// A `written` update of a document, which searches find at once when `refresh` says so.
fn done(
    meta: IndexMeta,
    shard: &Shard,
    (document, written, seen): ((String, Option<String>), Written, Option<Seen>),
    refresh: Refresh,
) -> Result<Updated, IndexError> {
    if written.outcome != Outcome::Noop {
        refresh.apply(shard)?;
    }
    let get = seen.as_ref().map(|seen| seen.get(&written));
    Ok(Updated::Written(Box::new(meta), document, written, get))
}
