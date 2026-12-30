//! `POST /_reindex`: copies the documents a query matches from one index expression into another index. Each node
//! copies its own primaries; a single node writes through `_bulk`, a cluster node through the cluster's `_bulk`.
//! With `source.remote`, one node reads the documents from another cluster ([`remote`], ADR 0136). A `script` may change
//! each document on its way (ADR 0486). It runs as a task, in the background with `wait_for_completion=false` (ADR 0041).
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/reindex/>

pub mod remote;
mod request;

use std::{sync::Arc, time::Instant};

use axum::{
    Extension,
    body::Bytes,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, Uri},
    response::Response,
};
use edgewit_core::{
    bulk::{self, Operation, Payload, source_line},
    engine::{Engine, peers::Peers},
    error::{ErrorKind, IndexError},
    progress::Progress,
    reindex::{self, Applied, Failure, Reindexed},
    restrict::restrict_meta,
    search::{Filters, Target},
};
use serde_json::{Value, json};

use crate::{
    cluster::take::{self, Take},
    delete_by_query::{CANCELED, answer, failure, late},
    documents::Refresh,
    error::OpenSearchError,
    ingest::{
        Ingest, Stage,
        batch::{Batch, Place, in_order},
    },
    params, render,
    search::scrolled,
    security::{
        Caller, bodies,
        restrictions::{self, Reader},
    },
    state::AppState,
    tasks::{self, rethrottle},
    workload::busy,
};

/// The action of the task a reindex runs as.
const ACTION: &str = "indices:data/write/reindex";

/// The parameters besides the global ones; those not read are accepted and change nothing.
const PARAMS: &[&str] = &[
    "refresh",
    "max_docs",
    "slices",
    "scroll",
    "requests_per_second",
    "require_alias",
    "wait_for_active_shards",
    "wait_for_completion",
    "timeout",
];

/// The transport header of a copy of whole documents, which a resize makes.
pub const WHOLE: &str = "x-edgewit-whole";

/// Handles `POST /_reindex`. A missing `dest` index is created first, with its matching template and the source's
/// mappings; in a cluster the coordinating node has created it already.
///
/// # Errors
///
/// 400 for a bad parameter or body, a script that fails, or a remote that `reindex.remote.allowlist` does not name, 404
/// for a missing source index, 409 when a document conflicted and `conflicts` is not `proceed`, 503 during recovery;
/// what a remote answers instead of its documents, with its status.
#[utoipa::path(
    post,
    path = "/_reindex",
    responses((status = 200, description = "`total`, `created`, `updated`, `batches` and the other counters."))
)]
pub async fn post(
    State(state): State<AppState>,
    ingest: Ingest,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    headers: HeaderMap,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let refresh = params::boolean(&query, "refresh")?.unwrap_or(false);
    let wait = tasks::api::waits(&query)?;
    let rate = rethrottle::check(&query)?;
    let started = Instant::now();
    let reader = Reader::new(caller.as_deref());
    let mut request = request::parse(&query, &body)?;
    if let Some(script) = request.script() {
        script
            .find(state.engine.scripts())
            .map_err(OpenSearchError::from)?;
    }
    let ingest = match &state.cluster {
        Some(cluster) => ingest.before_routing(cluster),
        None => ingest,
    };
    let engine = state.engine;
    let mut request = match request {
        request::Copy::Local(mut request) => {
            // A node of a cluster takes the header from other nodes only.
            request.whole = state.cluster.is_some() && headers.contains_key(WHOLE);
            request
        }
        request::Copy::Remote(request) => {
            let task = (ACTION, request.to_string());
            let remotes = Arc::clone(&state.node.remotes);
            let patience = remote::Patience::of(&state.node.settings);
            let runtime = tokio::runtime::Handle::current();
            let work: tasks::api::Work = Box::new(move |progress| {
                progress.pace().set(rate);
                let peers = engine.peers();
                let copy = (&*request, patience);
                let done = remotes.copy(&runtime, copy, progress, &mut |operations| {
                    let to = (&*engine, peers.as_deref());
                    write_moved(to, operations, refresh, &ingest, &request.dest)
                })?;
                Ok(done.respond(progress, started))
            });
            return tasks::api::run(&state.tasks, (wait, &headers), task, pretty, work).await;
        }
    };
    let take = Take::of(state.cluster.is_some(), &headers);
    if take == Take::Ask {
        return take::answer(request.max_docs, move |limit| {
            let source = targets(&engine, &reader, &request)?;
            reindex::first(&engine, source, &request, limit)
        })
        .await;
    }
    request.max_docs = take.limit(request.max_docs);
    let description = format!("reindex from [{}] to [{}]", request.source, request.dest);
    let work: tasks::api::Work = Box::new(move |progress| {
        progress.pace().set(rate);
        let peers = engine.peers();
        if peers.is_none()
            && let Some((dest, create)) = missing_dest(&engine, &reader, &body)
        {
            engine.create_index(&engine.new_for_write(&dest, &create)?)?;
        }
        let source = targets(&engine, &reader, &request)?;
        if take == Take::Late {
            let late = Reindexed {
                timed_out: true,
                ..Reindexed::default()
            };
            return Ok(respond(&late, progress, started));
        }
        let done = reindex::run(&engine, source, &request, progress, &mut |operations| {
            let to = (&*engine, peers.as_deref());
            write_moved(to, operations, refresh, &ingest, &request.dest)
        })?;
        Ok(respond(&done, progress, started))
    });
    let task = (ACTION, description);
    tasks::api::run(&state.tasks, (wait, &headers), task, pretty, work).await
}

/// The shards of this node that `request` reads as `reader`.
fn targets(
    engine: &Engine,
    reader: &Reader,
    request: &reindex::Request,
) -> Result<(Vec<Target>, Filters), IndexError> {
    scrolled::check_on_shards(&request.search, &request.source)?;
    let targets = restrictions::targets(engine, reader, &request.source)?;
    // A resize of the cluster goes on.
    if !request.whole {
        busy::refuse_search()?;
    }
    Ok(targets)
}

/// [`write()`] for the documents that the caller may write where a script moved them, away from `dest`; the others fail.
fn write_moved(
    (engine, peers): (&Engine, Option<&dyn Peers>),
    operations: Vec<Operation>,
    refresh: bool,
    ingest: &Ingest,
    dest: &str,
) -> Result<Vec<Applied>, IndexError> {
    let mut refused = Vec::new();
    let allowed = operations.into_iter().filter_map(|operation| {
        let caller = ingest.caller.as_ref();
        let caller = caller.filter(|_| operation.index != dest);
        let checked = caller.map_or(Ok(()), |caller| {
            bodies::allow_write(engine.catalog(), caller, &operation.index)
        });
        match checked {
            Ok(()) => Some(operation),
            Err(error) => {
                let kind = error.kind.as_str().to_owned();
                let reason = error.reason.clone();
                refused.push(Applied::Failed(Failure {
                    index: operation.index,
                    id: operation.id.unwrap_or_default(),
                    kind,
                    reason,
                    status: OpenSearchError::from(error).status().as_u16(),
                }));
                None
            }
        }
    });
    let allowed = allowed.collect();
    let mut done = write(engine, peers, allowed, refresh, Some(ingest))?;
    done.extend(refused);
    Ok(done)
}

/// Writes `operations` through the cluster's `_bulk` when `peers` is set, else through this node's, running their
/// ingest pipelines when `ingest` is set, as a `_bulk` does. A document a pipeline drops counts as updated, as in
/// OpenSearch, whose `_bulk` answers it as a `noop` of an `index` action.
pub(crate) fn write(
    engine: &Engine,
    peers: Option<&dyn Peers>,
    operations: Vec<Operation>,
    refresh: bool,
    ingest: Option<&Ingest>,
) -> Result<Vec<Applied>, IndexError> {
    let batch = match ingest {
        // The other nodes run the pipelines, as long as one of them is too old for documents past theirs.
        Some(ingest) if ingest.stage == Stage::Unrouted => {
            let batch = ingest.operations(engine, operations, None);
            batch.checked(engine, &ingest.auto_create)
        }
        _ => Batch {
            write: (0..)
                .map(|position| (position, 0))
                .zip(operations)
                .collect(),
            ..Batch::default()
        },
    };
    let (places, operations): (Vec<Place>, Vec<Operation>) = batch.write.into_iter().unzip();
    let written = match peers {
        _ if operations.is_empty() => Vec::new(),
        Some(peers) => {
            let ingested = ingest.is_none_or(|ingest| ingest.stage == Stage::Unrouted);
            let mut answer = peers
                .bulk(ndjson(&operations), refresh, ingested)
                .map_err(|reason| IndexError::of(ErrorKind::IoException, reason))?;
            match answer["items"].take() {
                Value::Array(items) => items,
                _ => Vec::new(),
            }
        }
        None => bulk::execute(engine, operations, refresh, &|meta, _| {
            meta.settings.followed(&meta.name)
        })?
        .into_iter()
        .map(|item| crate::bulk::render_item(item, Refresh::No))
        .collect(),
    };
    let mut items: Vec<(Place, Value)> = places.into_iter().zip(written).collect();
    let done = batch.done.into_iter();
    items.extend(done.map(|(place, done)| (place, done.render())));
    Ok(applied(in_order(items, &batch.split).iter()))
}

/// Whether the reindex `body` reads from another cluster.
#[must_use]
pub fn is_remote(body: &Value) -> bool {
    body.pointer("/source/remote").is_some()
}

/// The `dest` index a reindex body names and the body to create it with, when it is missing: the mappings of the
/// first source index, without the fields hidden from `reader`. Edgewit maps no field dynamically, so a destination with no mappings could take no document.
#[must_use]
pub fn missing_dest(engine: &Engine, reader: &Reader, body: &[u8]) -> Option<(String, Vec<u8>)> {
    let body: Value = serde_json::from_slice(body).ok()?;
    if is_remote(&body) {
        return None;
    }
    let dest = body["dest"]["index"].as_str()?;
    if engine.index(dest).is_ok() {
        return None;
    }
    let source = match &body["source"]["index"] {
        Value::Array(list) => list.first()?.as_str()?,
        index => index.as_str()?,
    };
    let mut names = engine.catalog().resolve(source).ok()?;
    names.sort();
    let meta = engine.catalog().get(names.first()?)?;
    let restrictions = reader.restrictions([&meta]).ok()?;
    let meta = restrict_meta(meta, &restrictions);
    let create = json!({"mappings": meta.mappings.render()});
    Some((dest.to_owned(), create.to_string().into_bytes()))
}

/// The `_bulk` body that writes `operations`.
pub(crate) fn ndjson(operations: &[Operation]) -> String {
    let mut lines = String::new();
    for operation in operations {
        let mut meta = json!({"_index": operation.index});
        if let Some(id) = &operation.id {
            meta["_id"] = id.as_str().into();
        }
        if let Some(pipeline) = &operation.pipeline {
            meta["pipeline"] = pipeline.as_str().into();
        }
        if let Some(routing) = &operation.routing {
            meta["routing"] = routing.as_str().into();
        }
        if let Some((version, kind)) = operation.if_match.version.named() {
            meta["version"] = version.into();
            meta["version_type"] = kind.into();
        }
        if operation.if_match.alias_only {
            meta["require_alias"] = true.into();
        }
        let action = json!({operation.action.as_str(): meta});
        lines.push_str(&action.to_string());
        lines.push('\n');
        if let Payload::Source(source) = &operation.payload {
            lines.push_str(&source_line(source));
        }
    }
    lines
}

/// What became of each item of a `_bulk` answer.
fn applied<'a>(items: impl Iterator<Item = &'a Value>) -> Vec<Applied> {
    items
        .filter_map(|item| item.as_object()?.values().next())
        .map(|item| {
            if let Some(error) = item.get("error") {
                let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
                return Applied::Failed(Failure {
                    index: text(&item["_index"]),
                    id: text(&item["_id"]),
                    kind: text(&error["type"]),
                    reason: text(&error["reason"]),
                    status: item["status"]
                        .as_u64()
                        .and_then(|s| u16::try_from(s).ok())
                        .unwrap_or(500),
                });
            }
            // An `index` or `create` answers `noop` only for a document a pipeline dropped, which OpenSearch's
            // reindex counts as updated.
            match item["result"].as_str() {
                Some("created") => Applied::Created,
                Some("deleted" | "not_found") => Applied::Deleted,
                _ => Applied::Updated,
            }
        })
        .collect()
}

/// The response's status and body.
fn respond(done: &Reindexed, progress: &Progress, started: Instant) -> (StatusCode, Value) {
    let failures: Vec<Value> = done
        .failures
        .iter()
        .map(|f| failure(&f.index, &f.id, &f.kind, &f.reason, f.status))
        .collect();
    let counters = [
        ("total", done.total),
        ("created", done.created),
        ("updated", done.updated),
        ("deleted", done.deleted),
        ("batches", done.batches),
        ("version_conflicts", done.version_conflicts),
        ("noops", done.noops),
    ];
    let (status, mut body) = answer(counters, &failures, (progress, started));
    if done.cancelled {
        body["canceled"] = CANCELED.into();
    }
    if done.timed_out {
        return late(body);
    }
    (status, body)
}

#[cfg(test)]
mod tests;
