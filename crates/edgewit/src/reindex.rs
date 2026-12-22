//! `POST /_reindex`: copies the documents a query matches from one index expression into another index. Each node
//! copies its own primaries; a single node writes through `_bulk`, a cluster node through the cluster's `_bulk`.
//! Scripts and remote sources are refused. It runs as a task, in the background with `wait_for_completion=false`
//! (ADR 0041).
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/reindex/>

use std::time::Instant;

use axum::{
    body::Bytes,
    extract::{FromRef, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_core::{
    bulk::{self, Operation, Payload},
    engine::{Engine, peers::Peers},
    error::{ErrorKind, IndexError},
    reindex::{self, Applied, Failure, Reindexed, Request},
    search,
};
use serde_json::{Map, Value, json};

use crate::{
    delete_by_query::{CANCELED, IN_A_CLUSTER, answer, failure},
    documents::Refresh,
    error::OpenSearchError,
    indices::create_index,
    ingest::{
        Ingest,
        apply::{Batch, Done},
    },
    params, render,
    state::AppState,
    tasks,
};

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

/// Handles `POST /_reindex`. A missing `dest` index is created first, with its matching template and the source's
/// mappings; in a cluster the coordinating node has created it already.
///
/// # Errors
///
/// 400 for a bad parameter or body (a script or a remote source included), 404 for a missing source index, 409 when
/// a document conflicted and `conflicts` is not `proceed`, 503 during recovery.
#[utoipa::path(
    post,
    path = "/_reindex",
    responses((status = 200, description = "`total`, `created`, `updated`, `batches` and the other counters."))
)]
pub async fn post(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let refresh = params::boolean(&query, "refresh")?.unwrap_or(false);
    let wait = tasks::api::waits(&query)?;
    if !wait && state.cluster.is_some() {
        return Err(OpenSearchError::illegal_argument(IN_A_CLUSTER).into());
    }
    let started = Instant::now();
    let request = parse(&query, &body)?;
    let description = format!("reindex from [{}] to [{}]", request.source, request.dest);
    let ingest = Ingest::from_ref(&state);
    let engine = state.engine;
    let work: tasks::api::Work = Box::new(move |progress| {
        let peers = engine.peers();
        if peers.is_none()
            && let Some((dest, create)) = missing_dest(&engine, &body)
        {
            create_index(&engine, &dest, &create)?;
        }
        let done = reindex::run(&engine, &request, progress, &mut |operations| {
            write(
                &engine,
                peers.as_deref(),
                operations,
                refresh,
                Some(&ingest),
            )
        })?;
        Ok(respond(&done, started))
    });
    let task = ("indices:data/write/reindex", description);
    tasks::api::run(&state.tasks, wait, task, pretty, work).await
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
    if let Some(peers) = peers {
        let answer = peers
            .bulk(ndjson(&operations), refresh)
            .map_err(|reason| IndexError::of(ErrorKind::IoException, reason))?;
        return Ok(applied(answer["items"].as_array().into_iter().flatten()));
    }
    let batch = match ingest {
        Some(ingest) => ingest.operations(engine, operations, None),
        None => Batch {
            write: operations.into_iter().enumerate().collect(),
            ..Batch::default()
        },
    };
    let (positions, operations): (Vec<usize>, Vec<Operation>) = batch.write.into_iter().unzip();
    let written = bulk::execute(engine, operations, refresh, &|meta, _| {
        meta.settings.followed(&meta.name)
    })?;
    let mut items: Vec<(usize, Value)> = positions
        .into_iter()
        .zip(written)
        .map(|(position, item)| (position, crate::bulk::render_item(item, Refresh::No)))
        .collect();
    items.extend(batch.done.into_iter().map(|(position, done)| {
        let item = match done {
            Done::Failed(item) => crate::bulk::render_item(item, Refresh::No),
            Done::Dropped { action, .. } => json!({action.as_str(): {"result": "noop"}}),
        };
        (position, item)
    }));
    items.sort_by_key(|(position, _)| *position);
    Ok(applied(items.iter().map(|(_, item)| item)))
}

/// The `dest` index a reindex body names and the body to create it with, when it is missing: the mappings of the
/// first source index. Edgewit maps no field dynamically, so a destination with no mappings could take no document.
#[must_use]
pub fn missing_dest(engine: &Engine, body: &[u8]) -> Option<(String, Vec<u8>)> {
    let body: Value = serde_json::from_slice(body).ok()?;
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
    let create = json!({"mappings": meta.mappings.render()});
    Some((dest.to_owned(), create.to_string().into_bytes()))
}

/// The request from the URL parameters and the body.
fn parse(query: &[(String, String)], body: &[u8]) -> Result<Request, OpenSearchError> {
    let body: Map<String, Value> = match serde_json::from_slice(body) {
        Ok(Value::Object(body)) => body,
        _ => return Err(IndexError::parse("request body is required").into()),
    };
    let mut proceed = false;
    let mut max_docs = params::last(query, "max_docs")
        .map(str::to_owned)
        .map(Value::String);
    let (mut source, mut dest) = (None, None);
    for (name, value) in &body {
        match name.as_str() {
            "source" => source = value.as_object(),
            "dest" => dest = value.as_object(),
            "max_docs" | "size" => max_docs = Some(value.clone()),
            "conflicts" => proceed = conflicts(value)?,
            "script" => return Err(no_scripts()),
            other => return Err(unknown(other)),
        }
    }
    let mut errors = Vec::new();
    let source = source.cloned().unwrap_or_default();
    let dest = dest.cloned().unwrap_or_default();
    let indices = match &source.get("index") {
        Some(Value::String(index)) => vec![index.clone()],
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    };
    if indices.is_empty() {
        errors.push("use _all if you really want to copy from all existing indexes".to_owned());
    }
    let dest_index = dest
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if dest_index.is_empty() {
        errors.push("index must be specified".to_owned());
    } else if indices.contains(&dest_index) {
        errors.push(format!(
            "reindex cannot write into an index its reading from [{dest_index}]"
        ));
    }
    if !errors.is_empty() {
        return Err(validation(&errors));
    }
    let (search_body, size) = source_parts(&source)?;
    let (create, pipeline) = dest_parts(&dest)?;
    let node = search::request::body(Value::Object(search_body).to_string().as_bytes())
        .map_err(OpenSearchError::from)?;
    let parsed = search::request::search(node.as_ref(), None, None)?;
    let max_docs = max_docs.map(|value| number(&value)).transpose()?;
    if max_docs.is_some_and(|max| max < 1) {
        return Err(OpenSearchError::illegal_argument(
            "[max_docs] should be >= [slices]",
        ));
    }
    Ok(Request {
        source: indices.join(","),
        query: parsed.query,
        size,
        max_docs: max_docs.and_then(|max| u64::try_from(max).ok()),
        proceed,
        dest: dest_index,
        create,
        pipeline,
    })
}

/// `dest.op_type` (whether it is `create`) and `dest.pipeline`.
fn dest_parts(dest: &Map<String, Value>) -> Result<(bool, Option<String>), OpenSearchError> {
    let create = match dest.get("op_type").and_then(Value::as_str) {
        None | Some("index") => false,
        Some("create") => true,
        Some(other) => {
            return Err(OpenSearchError::illegal_argument(format!(
                "op_type must be [index] or [create] but was [{other}]"
            )));
        }
    };
    let pipeline = match dest.get("pipeline") {
        None | Some(Value::Null) => None,
        Some(Value::String(pipeline)) => Some(pipeline.clone()),
        Some(other) => {
            let cause = IndexError::of(
                ErrorKind::XContentParseException,
                format!(
                    "[dest] pipeline doesn't support values of type: {}",
                    bulk::token(other)
                ),
            );
            return Err(IndexError::of(
                ErrorKind::XContentParseException,
                "[reindex] failed to parse field [dest]",
            )
            .with_caused_by(cause)
            .into());
        }
    };
    if let Some(other) = dest
        .keys()
        .find(|key| !matches!(key.as_str(), "index" | "op_type" | "pipeline"))
    {
        return Err(unknown(&format!("dest.{other}")));
    }
    Ok((create, pipeline))
}

/// The search body (`query`) and the batch size of `source`.
fn source_parts(
    source: &Map<String, Value>,
) -> Result<(Map<String, Value>, usize), OpenSearchError> {
    let mut search_body = Map::new();
    let mut size = edgewit_core::delete_by_query::BATCH_SIZE;
    for (name, value) in source {
        match name.as_str() {
            "index" => {}
            "query" => {
                search_body.insert(name.clone(), value.clone());
            }
            "size" => {
                size = value
                    .as_u64()
                    .and_then(|size| usize::try_from(size).ok())
                    .unwrap_or(size);
            }
            "remote" => {
                return Err(OpenSearchError::illegal_argument(
                    "[remote] is not supported by Edgewit: reindex copies within the cluster only",
                ));
            }
            other => return Err(unknown(&format!("source.{other}"))),
        }
    }
    Ok((search_body, size))
}

fn conflicts(value: &Value) -> Result<bool, OpenSearchError> {
    match value.as_str() {
        Some("abort") => Ok(false),
        Some("proceed") => Ok(true),
        _ => Err(OpenSearchError::illegal_argument(format!(
            "conflicts may only be \"proceed\" or \"abort\" but was [{}]",
            value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned)
        ))),
    }
}

fn number(value: &Value) -> Result<i64, OpenSearchError> {
    match value {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
    .ok_or_else(|| {
        OpenSearchError::illegal_argument(format!(
            "Failed to parse int parameter [max_docs] with value [{value}]"
        ))
    })
}

fn no_scripts() -> OpenSearchError {
    OpenSearchError::illegal_argument(
        "[script] is not supported by Edgewit: there is no scripting language",
    )
}

fn unknown(name: &str) -> OpenSearchError {
    IndexError::parse(format!("[reindex] unknown field [{name}]")).into()
}

fn validation(errors: &[String]) -> OpenSearchError {
    let listed = errors
        .iter()
        .enumerate()
        .map(|(n, error)| format!("{}: {error};", n + 1))
        .collect::<Vec<_>>()
        .concat();
    IndexError::of(
        ErrorKind::ActionRequestValidationException,
        format!("Validation Failed: {listed}"),
    )
    .into()
}

/// The `_bulk` body that writes `operations`.
fn ndjson(operations: &[Operation]) -> String {
    let mut lines = String::new();
    for operation in operations {
        let mut meta = json!({"_index": operation.index, "_id": operation.id});
        if let Some(pipeline) = &operation.pipeline {
            meta["pipeline"] = pipeline.as_str().into();
        }
        let action = json!({operation.action.as_str(): meta});
        lines.push_str(&action.to_string());
        lines.push('\n');
        if let Payload::Source(source) = &operation.payload {
            lines.push_str(source);
            lines.push('\n');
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
                _ => Applied::Updated,
            }
        })
        .collect()
}

/// The response's status and body.
fn respond(done: &Reindexed, started: Instant) -> (StatusCode, Value) {
    let failures: Vec<Value> = done
        .failures
        .iter()
        .map(|f| failure(&f.index, &f.id, &f.kind, &f.reason, f.status))
        .collect();
    let counters = [
        ("total", done.total),
        ("created", done.created),
        ("updated", done.updated),
        ("deleted", 0),
        ("batches", done.batches),
        ("version_conflicts", done.version_conflicts),
        ("noops", done.noops),
    ];
    let (status, mut body) = answer(counters, &failures, started);
    if done.cancelled {
        body["canceled"] = CANCELED.into();
    }
    (status, body)
}

#[cfg(test)]
mod tests;
