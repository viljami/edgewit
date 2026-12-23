//! `GET /_edgewit/{index}/_changes`: the change feed (ADR 0074), an Edgewit-only endpoint. The operations of one
//! index since a cursor, so another system can follow it, waiting for the next one if asked to, and as the user's
//! document- and field-level security shows them (ADR 0164).

use std::{sync::Arc, time::Duration};

use axum::{
    Extension,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{
    catalog::IndexMeta,
    changes::{Change, DEFAULT_SIZE, MAX_SIZE, Page},
    engine::Engine,
    units,
    wal::Op,
};
use serde_json::{Map, Value, json};

use crate::{
    cluster::Cluster,
    error::OpenSearchError,
    indices::{blocking, reject_path},
    params, render,
    security::{Caller, restrictions::Reader},
};

/// How long a waiting read waits when `timeout` is not given.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The longest a read may wait: a connection that lost its client, or a user who lost a role, is noticed after.
const LONGEST: Duration = Duration::from_secs(300);

/// How often a waiting read looks for a change: a fraction of the second between two refreshes. A look at a shard with
/// nothing new reads no document.
const LOOK: Duration = Duration::from_millis(200);

/// Handles `GET /_edgewit/{index}/_changes`: each document last written since the cursor `since` and each delete
/// since, in `(_seq_no, _shard)` order, as the last refresh left the index, and `next`, the cursor to read from next.
/// With `wait_for_changes=true` a read that finds nothing answers once there is a change, or after `timeout`.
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
        ("_source" = Option<bool>, Query, description = "Whether index changes carry their `_source` (default true)."),
        ("wait_for_changes" = Option<bool>, Query, description = "Whether a read that finds no change waits for one (default false)."),
        ("timeout" = Option<String>, Query, description = "How long it waits, up to `5m` (default `30s`), then answers without changes.")
    ),
    responses(
        (status = 200, description = "`_index`, `changes` and `next`; for a user with document-level security also `hidden`.", content_type = "application/json"),
        (status = 410, description = "The cursor needs deletes the shard no longer keeps.")
    )
)]
pub async fn get(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    caller: Option<Extension<Caller>>,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    params::check(
        &uri,
        &query,
        &["since", "size", "_source", "wait_for_changes", "timeout"],
    )?;
    let pretty = render::is_pretty(&query)?;
    let size = size(&query)?;
    let with_source = params::boolean(&query, "_source")?.unwrap_or(true);
    let wait = wait(&query)?;
    let reader = Reader::new(caller.as_deref());
    let read = Read {
        engine,
        cluster,
        index,
        size,
        reader,
    };
    let (meta, page) = read
        .page_within(params::last(&query, "since").map(str::to_owned), wait)
        .await?;
    let changes = page
        .changes
        .into_iter()
        .map(|change| render_change(change, with_source))
        .collect::<Result<Vec<_>, _>>()?;
    let mut body = json!({"_index": meta.name, "changes": changes, "next": page.next.to_string()});
    if read.hides(&meta)? {
        body["hidden"] = page.hidden.into();
    }
    Ok(render::json(&body, pretty))
}

/// What a request reads.
struct Read {
    engine: Arc<Engine>,
    cluster: Option<Arc<Cluster>>,
    index: String,
    size: usize,
    reader: Reader,
}

impl Read {
    /// The changes since `since`, as they are now or, when there are none, as soon as there is one within `wait`.
    async fn page_within(
        &self,
        mut since: Option<String>,
        wait: Duration,
    ) -> Result<(IndexMeta, Page), Response> {
        let end = tokio::time::Instant::now() + wait;
        loop {
            let (meta, page) = self.page(since).await?;
            let now = tokio::time::Instant::now();
            if !page.changes.is_empty() || page.hidden > 0 || now >= end {
                return Ok((meta, page));
            }
            since = Some(page.next.to_string());
            tokio::time::sleep_until(end.min(now + LOOK)).await;
        }
    }

    async fn page(&self, since: Option<String>) -> Result<(IndexMeta, Page), Response> {
        let (index, since, size) = (&self.index, since.as_deref(), self.size);
        if let Some(cluster) = &self.cluster {
            let engine = &self.engine;
            return crate::cluster::feed::changes(
                cluster,
                engine,
                index,
                since,
                size,
                &self.reader,
            )
            .await;
        }
        let (engine, reader) = (Arc::clone(&self.engine), self.reader.clone());
        let (index, since) = (index.clone(), since.map(str::to_owned));
        let restriction = move |meta: &IndexMeta| reader.restriction(meta);
        Ok(blocking(move || engine.changes(&index, since.as_deref(), size, restriction)).await?)
    }

    /// Whether the user's roles hide documents of `meta`.
    fn hides(&self, meta: &IndexMeta) -> Result<bool, OpenSearchError> {
        let restriction = self.reader.restriction(meta)?;
        Ok(restriction.is_some_and(|restriction| restriction.query.is_some()))
    }
}

/// How long a read without changes waits for one: not at all unless `wait_for_changes=true`.
fn wait(query: &[(String, String)]) -> Result<Duration, OpenSearchError> {
    let timeout = params::last(query, "timeout");
    let waits = params::boolean(query, "wait_for_changes")?.unwrap_or(false);
    match (waits, timeout) {
        (false, None) => Ok(Duration::ZERO),
        (false, Some(_)) => Err(OpenSearchError::illegal_argument(
            "[timeout] is how long [wait_for_changes=true] waits, which is not set".to_owned(),
        )),
        (true, None) => Ok(TIMEOUT),
        (true, Some(value)) => units::time_value("timeout", value)?
            .filter(|timeout| *timeout <= LONGEST)
            .ok_or_else(|| {
                OpenSearchError::illegal_argument(format!(
                    "[timeout] must be at most [5m], but was [{value}]"
                ))
            }),
    }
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
