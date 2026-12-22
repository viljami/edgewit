//! `GET /_edgewit/{index}/_changes`: the change feed (ADR 0074), an Edgewit-only endpoint. The operations of one
//! index since a cursor, so another system can follow it.

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{
    changes::{Change, DEFAULT_SIZE, MAX_SIZE},
    engine::Engine,
    wal::Op,
};
use serde_json::{Map, Value, json};

use crate::{
    cluster::Cluster,
    error::OpenSearchError,
    indices::{blocking, reject_path},
    params, render,
};

/// Handles `GET /_edgewit/{index}/_changes`: each document last written since the cursor `since` and each delete
/// since, in `(_seq_no, _shard)` order, as the last refresh left the index, and `next`, the cursor to read from next.
///
/// # Errors
///
/// 400 for a bad parameter or cursor, 404 for a missing index, 410 when the shard no longer keeps the deletes the
/// cursor needs (read again from `since=0`), 503 during recovery.
#[utoipa::path(
    get,
    path = "/_edgewit/{index}/_changes",
    params(
        ("index" = String, Path, description = "The index, or an alias of exactly one index."),
        ("since" = Option<String>, Query, description = "The cursor: one `_seq_no` per shard, comma-separated, as the last answer's `next` gives it. Left out: from the start."),
        ("size" = Option<u32>, Query, description = "The most changes to answer, 1 to 10000 (default 1000)."),
        ("_source" = Option<bool>, Query, description = "Whether index changes carry their `_source` (default true).")
    ),
    responses(
        (status = 200, description = "`_index`, `changes` and `next`.", content_type = "application/json"),
        (status = 410, description = "The cursor needs deletes the shard no longer keeps.")
    )
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    params::check(&uri, &query, &["since", "size", "_source"])?;
    let pretty = render::is_pretty(&query)?;
    let size = size(&query)?;
    let with_source = params::boolean(&query, "_source")?.unwrap_or(true);
    let since = params::last(&query, "since").map(str::to_owned);
    let (meta, page) = match cluster {
        Some(cluster) => {
            crate::cluster::feed::changes(&cluster, &engine, &index, since.as_deref(), size).await?
        }
        None => blocking(move || engine.changes(&index, since.as_deref(), size)).await?,
    };
    let changes = page
        .changes
        .into_iter()
        .map(|change| render_change(change, with_source))
        .collect::<Result<Vec<_>, _>>()?;
    let body = json!({"_index": meta.name, "changes": changes, "next": page.next.to_string()});
    Ok(render::json(&body, pretty))
}

fn size(query: &[(String, String)]) -> Result<usize, OpenSearchError> {
    let Some(value) = params::last(query, "size") else {
        return Ok(DEFAULT_SIZE);
    };
    value
        .parse::<usize>()
        .ok()
        .filter(|size| (1..=MAX_SIZE).contains(size))
        .ok_or_else(|| {
            OpenSearchError::illegal_argument(format!(
                "[size] must be a number from 1 to {MAX_SIZE}, but was [{value}]"
            ))
        })
}

fn render_change(change: Change, with_source: bool) -> Result<Value, OpenSearchError> {
    let record = change.record;
    let mut body = Map::new();
    body.insert("_shard".to_owned(), change.shard.into());
    body.insert("_seq_no".to_owned(), record.seq_no.into());
    body.insert("_id".to_owned(), record.id.into());
    body.insert("_version".to_owned(), record.version.into());
    let op = match record.op {
        Op::Index => "index",
        Op::Delete => "delete",
    };
    body.insert("op".to_owned(), op.into());
    if let (true, Some(source)) = (with_source, record.source) {
        let source: Value = serde_json::from_str(&source).map_err(|error| {
            OpenSearchError::from(edgewit_core::error::IndexError::from(
                std::io::Error::other(error),
            ))
        })?;
        body.insert("_source".to_owned(), source);
    }
    Ok(Value::Object(body))
}
