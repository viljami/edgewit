//! `POST|PUT /_bulk` and `POST|PUT /{index}/_bulk` (spec §5, ADR 0007): the NDJSON body is read as it arrives and
//! run in batches, so a large bulk never sits fully in memory. The next chunk is read only once the batch before it
//! is written, which is the backpressure: the client's sends wait on TCP flow control.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/bulk/>

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::Response,
};
use edgewit_core::{
    bulk::{self, Action, Item, Operation, Parser},
    engine::Engine,
    error::IndexError,
    shard::Outcome,
};
use http_body_util::BodyExt;
use serde_json::{Map, Value, json};

use crate::{
    active_shards::ActiveShards,
    documents::{INDEX_PARAMS, Refresh},
    error::OpenSearchError,
    indices::{blocking, reject_path},
    ingest::{Ingest, apply::Done},
    params, render,
};

/// A batch is written once it holds this many operations or source bytes, whichever comes first.
const BATCH_OPERATIONS: usize = 1000;
const BATCH_BYTES: usize = 4 << 20;

/// Handles `POST /_bulk`: each action names its index.
///
/// # Errors
///
/// OpenSearch's request-level 400s (empty body, malformed or unterminated NDJSON, a missing index or id), and 503
/// during recovery. Failures of single operations are items of a 200.
#[utoipa::path(
    post,
    path = "/_bulk",
    request_body(content = String, content_type = "application/x-ndjson", description = "Action and source lines."),
    responses((status = 200, description = "One item per operation; `errors` tells whether any failed."))
)]
pub async fn post_all(
    State(engine): State<Arc<Engine>>,
    State(ingest): State<Ingest>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, Response> {
    let replay = crate::ccr::is_replay(&headers);
    run(
        (engine, ingest, replay),
        &Method::POST,
        None,
        &uri,
        &query,
        body,
    )
    .await
}

/// Handles `PUT /_bulk`, the same as `POST`.
///
/// # Errors
///
/// Those of `POST /_bulk`.
#[utoipa::path(
    put,
    path = "/_bulk",
    request_body(content = String, content_type = "application/x-ndjson", description = "Action and source lines."),
    responses((status = 200, description = "One item per operation; `errors` tells whether any failed."))
)]
pub async fn put_all(
    State(engine): State<Arc<Engine>>,
    State(ingest): State<Ingest>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, Response> {
    let replay = crate::ccr::is_replay(&headers);
    run(
        (engine, ingest, replay),
        &Method::PUT,
        None,
        &uri,
        &query,
        body,
    )
    .await
}

/// Handles `POST /{index}/_bulk`: actions without `_index` write to `index`.
///
/// # Errors
///
/// Those of `POST /_bulk`.
#[utoipa::path(
    post,
    path = "/{index}/_bulk",
    params(("index" = String, Path, description = "The index for actions that name none.")),
    request_body(content = String, content_type = "application/x-ndjson", description = "Action and source lines."),
    responses((status = 200, description = "One item per operation; `errors` tells whether any failed."))
)]
pub async fn post(
    State(engine): State<Arc<Engine>>,
    State(ingest): State<Ingest>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, Response> {
    let replay = crate::ccr::is_replay(&headers);
    run(
        (engine, ingest, replay),
        &Method::POST,
        Some(index),
        &uri,
        &query,
        body,
    )
    .await
}

/// Handles `PUT /{index}/_bulk`, the same as `POST`.
///
/// # Errors
///
/// Those of `POST /_bulk`.
#[utoipa::path(
    put,
    path = "/{index}/_bulk",
    params(("index" = String, Path, description = "The index for actions that name none.")),
    request_body(content = String, content_type = "application/x-ndjson", description = "Action and source lines."),
    responses((status = 200, description = "One item per operation; `errors` tells whether any failed."))
)]
pub async fn put(
    State(engine): State<Arc<Engine>>,
    State(ingest): State<Ingest>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, Response> {
    let replay = crate::ccr::is_replay(&headers);
    run(
        (engine, ingest, replay),
        &Method::PUT,
        Some(index),
        &uri,
        &query,
        body,
    )
    .await
}

/// Checks the index and the parameters in a request's URL.
///
/// # Errors
///
/// OpenSearch's 400 for one that it refuses.
pub(crate) fn check(
    method: &Method,
    index: Option<&str>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<(), Response> {
    if let Some(index) = index {
        reject_path(method, uri.path(), index)?;
    }
    params::check(uri, query, INDEX_PARAMS)?;
    Refresh::parse(query)?;
    ActiveShards::parse(query)?;
    render::is_pretty(query)?;
    Ok(())
}

async fn run(
    (engine, ingest, replay): (Arc<Engine>, Ingest, bool),
    method: &Method,
    index: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
    body: Body,
) -> Result<Response, Response> {
    check(method, index.as_deref(), uri, query)?;
    let refresh = Refresh::parse(query)?;
    let active = Arc::new(ActiveShards::parse(query)?);
    let pretty = render::is_pretty(query)?;
    let started = Instant::now();
    let writer = Writer {
        engine,
        ingest,
        pipeline: params::last(query, "pipeline").map(str::to_owned),
        refresh: refresh != Refresh::No,
        active,
        replay,
    };
    let parser = Parser::new(index).with_routing(crate::documents::read::routing(query));
    let (entries, ingest_took) = read(&writer, parser, body).await?;
    let errors = entries
        .iter()
        .any(|entry| matches!(entry, Entry::Item(item) if item.result.is_err()));
    let items: Vec<Value> = entries
        .into_iter()
        .map(|entry| match entry {
            Entry::Item(item) => render_item(item, refresh),
            Entry::Dropped { action, index, id } => {
                let mut fields = crate::documents::dropped(&index, &id);
                fields["status"] = 200.into();
                json!({action.as_str(): fields})
            }
        })
        .collect();
    let millis = |elapsed: Duration| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
    let mut answer = json!({"took": millis(started.elapsed()), "errors": errors, "items": items});
    if let Some(ingest_took) = ingest_took {
        answer["ingest_took"] = millis(ingest_took).into();
    }
    Ok(render::json(&answer, pretty))
}

/// What a bulk request writes with.
struct Writer {
    engine: Arc<Engine>,
    ingest: Ingest,
    /// The `pipeline` parameter: the pipeline of an `index` or `create` whose action names none.
    pipeline: Option<String>,
    refresh: bool,
    active: Arc<ActiveShards>,
    /// Cross-cluster replication's replay, the one writer of follower indices (ADR 0087).
    replay: bool,
}

/// One entry of `items`.
enum Entry {
    Item(Item),
    /// An ingest pipeline dropped the document.
    Dropped {
        action: Action,
        index: String,
        id: String,
    },
}

/// Reads the body chunk by chunk and writes each full batch before reading on. Returns the entries, and how long
/// ingest pipelines took when any ran.
async fn read(
    writer: &Writer,
    parser: Parser,
    mut body: Body,
) -> Result<(Vec<Entry>, Option<Duration>), OpenSearchError> {
    let mut items = Vec::new();
    let mut ingest_took: Option<Duration> = None;
    let mut lines = Lines::new(parser);
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|err| {
            if crate::limits::is_too_large(&err) {
                OpenSearchError::too_large()
            } else {
                OpenSearchError::illegal_argument(err.to_string())
            }
        })?;
        if let Ok(chunk) = frame.into_data() {
            lines.chunk(&chunk)?;
        }
        if lines.is_full() {
            write(writer, lines.take(), &mut items, &mut ingest_took).await?;
        }
    }
    let last = lines.finish(!items.is_empty())?;
    write(writer, last, &mut items, &mut ingest_took).await?;
    Ok((items, ingest_took))
}

/// Splits the body into lines, which may span chunks, and gathers their operations into a batch.
struct Lines {
    parser: Parser,
    /// The bytes after the last newline.
    partial: Vec<u8>,
    operations: Vec<Operation>,
    bytes: usize,
    empty: bool,
}

impl Lines {
    fn new(parser: Parser) -> Self {
        Self {
            parser,
            partial: Vec::new(),
            operations: Vec::new(),
            bytes: 0,
            empty: true,
        }
    }

    fn chunk(&mut self, chunk: &[u8]) -> Result<(), OpenSearchError> {
        self.empty &= chunk.is_empty();
        self.partial.extend_from_slice(chunk);
        let mut start = 0;
        while let Some(end) = self.partial[start..].iter().position(|&byte| byte == b'\n') {
            let line = &self.partial[start..start + end];
            if let Some(operation) = self.parser.line(&String::from_utf8_lossy(line))? {
                self.operations.push(operation);
                self.bytes += line.len();
            }
            start += end + 1;
        }
        self.partial.drain(..start);
        Ok(())
    }

    fn is_full(&self) -> bool {
        self.operations.len() >= BATCH_OPERATIONS || self.bytes >= BATCH_BYTES
    }

    fn take(&mut self) -> Vec<Operation> {
        self.bytes = 0;
        std::mem::take(&mut self.operations)
    }

    /// The last batch, once the body has ended well. It waits for the end of the body, so a request that fits one
    /// batch is refused whole when it ends badly, as OpenSearch refuses it.
    fn finish(mut self, written: bool) -> Result<Vec<Operation>, OpenSearchError> {
        let none = !written && self.operations.is_empty();
        ended(self.empty, !self.partial.is_empty(), none)?;
        Ok(self.take())
    }
}

/// Checks how a body ended: `empty`, with a `partial` last line, or with `none` of its operations left.
///
/// # Errors
///
/// OpenSearch's 400 for each.
pub(crate) fn ended(empty: bool, partial: bool, none: bool) -> Result<(), OpenSearchError> {
    if empty {
        return Err(IndexError::parse("request body is required").into());
    }
    if partial {
        return Err(OpenSearchError::illegal_argument(
            "The bulk request must be terminated by a newline [\\n]",
        ));
    }
    if none {
        return Err(IndexError::validation("no requests added").into());
    }
    Ok(())
}

/// Runs the ingest pipelines of `operations`, writes what they leave, and adds the entries to `items` in order.
async fn write(
    writer: &Writer,
    operations: Vec<Operation>,
    items: &mut Vec<Entry>,
    ingest_took: &mut Option<Duration>,
) -> Result<(), OpenSearchError> {
    if operations.is_empty() {
        return Ok(());
    }
    let engine = Arc::clone(&writer.engine);
    let ingest = writer.ingest.clone();
    let pipeline = writer.pipeline.clone();
    let active = Arc::clone(&writer.active);
    let refresh = writer.refresh;
    let replay = writer.replay;
    let (entries, took) = blocking(move || {
        let mut batch = ingest.operations(&engine, operations, pipeline.as_deref());
        if !replay {
            batch.create_missing(&engine, &ingest.auto_create);
        }
        let (positions, operations): (Vec<usize>, Vec<Operation>) = batch.write.into_iter().unzip();
        let written = bulk::execute(&engine, operations, refresh, &|meta, shard| {
            if !replay {
                meta.settings.followed(&meta.name)?;
            }
            active.wait(meta, shard)
        })?;
        let mut entries: Vec<(usize, Entry)> = positions
            .into_iter()
            .zip(written)
            .map(|(position, item)| (position, Entry::Item(item)))
            .collect();
        entries.extend(batch.done.into_iter().map(|(position, done)| {
            let entry = match done {
                Done::Failed(item) => Entry::Item(item),
                Done::Dropped { action, index, id } => Entry::Dropped { action, index, id },
            };
            (position, entry)
        }));
        entries.sort_by_key(|(position, _)| *position);
        Ok((entries, batch.took))
    })
    .await?;
    items.extend(entries.into_iter().map(|(_, entry)| entry));
    if let Some(took) = took {
        *ingest_took = Some(ingest_took.unwrap_or_default() + took);
    }
    Ok(())
}

/// One entry of `items`: `{"<action>": {...}}` with OpenSearch's fields and the item's HTTP status.
pub(crate) fn render_item(item: Item, refresh: Refresh) -> Value {
    let mut fields = Map::new();
    fields.insert("_index".into(), item.index.into());
    // An operation refused before it got an id has none, as in OpenSearch.
    let id = Some(item.id).filter(|id| !id.is_empty());
    fields.insert("_id".into(), id.into());
    let status = match item.result {
        Ok(written) => {
            fields.insert("_version".into(), written.version.into());
            fields.insert("result".into(), written.outcome.as_str().into());
            // A noop still counts its primary in `_bulk`, as OpenSearch reports it.
            let successful = written.copies.max(1);
            fields.insert(
                "_shards".into(),
                json!({"total": item.copies, "successful": successful, "failed": 0}),
            );
            fields.insert("_seq_no".into(), written.seq_no.into());
            fields.insert("_primary_term".into(), written.primary_term.into());
            if refresh == Refresh::Yes && written.outcome != Outcome::Noop {
                fields.insert("forced_refresh".into(), true.into());
            }
            match written.outcome {
                Outcome::Created => StatusCode::CREATED,
                Outcome::NotFound => StatusCode::NOT_FOUND,
                Outcome::Updated | Outcome::Deleted | Outcome::Noop => StatusCode::OK,
            }
        }
        Err(error) => {
            let error = OpenSearchError::from(error);
            fields.insert("error".into(), Value::Object(error.cause()));
            error.status()
        }
    };
    fields.insert("status".into(), status.as_u16().into());
    let mut entry = Map::new();
    entry.insert(item.action.as_str().into(), Value::Object(fields));
    Value::Object(entry)
}

#[cfg(test)]
mod tests;
