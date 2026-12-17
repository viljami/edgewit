//! `POST|PUT /_bulk` and `POST|PUT /{index}/_bulk` (spec §5, ADR 0007): the NDJSON body is read as it arrives and
//! run in batches, so a large bulk never sits fully in memory. The next chunk is read only once the batch before it
//! is written, which is the backpressure: the client's sends wait on TCP flow control.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/bulk/>

use std::{sync::Arc, time::Instant};

use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{Method, StatusCode, Uri},
    response::Response,
};
use edgewit_core::{
    bulk::{self, Item, Operation, Parser},
    engine::Engine,
    error::IndexError,
    shard::Outcome,
};
use http_body_util::BodyExt;
use serde_json::{Map, Value, json};

use crate::{
    active_shards::ActiveShards,
    documents::{Refresh, WRITE_PARAMS},
    error::OpenSearchError,
    indices::{blocking, reject_path},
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
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Body,
) -> Result<Response, Response> {
    run(engine, &Method::POST, None, &uri, &query, body).await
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
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Body,
) -> Result<Response, Response> {
    run(engine, &Method::PUT, None, &uri, &query, body).await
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
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Body,
) -> Result<Response, Response> {
    run(engine, &Method::POST, Some(index), &uri, &query, body).await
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
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Body,
) -> Result<Response, Response> {
    run(engine, &Method::PUT, Some(index), &uri, &query, body).await
}

async fn run(
    engine: Arc<Engine>,
    method: &Method,
    index: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
    body: Body,
) -> Result<Response, Response> {
    if let Some(index) = &index {
        reject_path(method, uri.path(), index)?;
    }
    params::check(uri, query, WRITE_PARAMS)?;
    let refresh = Refresh::parse(query)?;
    let active = Arc::new(ActiveShards::parse(query)?);
    let pretty = render::is_pretty(query)?;
    let started = Instant::now();
    let items = read(
        &engine,
        Parser::new(index),
        body,
        refresh != Refresh::No,
        &active,
    )
    .await?;
    let errors = items.iter().any(|item| item.result.is_err());
    let items: Vec<Value> = items
        .into_iter()
        .map(|item| render_item(item, refresh))
        .collect();
    let took = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(render::json(
        &json!({"took": took, "errors": errors, "items": items}),
        pretty,
    ))
}

/// Reads the body chunk by chunk and writes each full batch before reading on.
async fn read(
    engine: &Arc<Engine>,
    parser: Parser,
    mut body: Body,
    refresh: bool,
    active: &Arc<ActiveShards>,
) -> Result<Vec<Item>, OpenSearchError> {
    let mut items = Vec::new();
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
            items.extend(write(engine, lines.take(), refresh, active).await?);
        }
    }
    let last = lines.finish(!items.is_empty())?;
    items.extend(write(engine, last, refresh, active).await?);
    Ok(items)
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
        if self.empty {
            return Err(IndexError::parse("request body is required").into());
        }
        if !self.partial.is_empty() {
            return Err(OpenSearchError::illegal_argument(
                "The bulk request must be terminated by a newline [\\n]",
            ));
        }
        if !written && self.operations.is_empty() {
            return Err(IndexError::validation("no requests added").into());
        }
        Ok(self.take())
    }
}

async fn write(
    engine: &Arc<Engine>,
    operations: Vec<Operation>,
    refresh: bool,
    active: &Arc<ActiveShards>,
) -> Result<Vec<Item>, OpenSearchError> {
    if operations.is_empty() {
        return Ok(Vec::new());
    }
    let engine = Arc::clone(engine);
    let active = Arc::clone(active);
    blocking(move || {
        bulk::execute(&engine, operations, refresh, &|meta, shard| {
            active.wait(meta, shard)
        })
    })
    .await
}

/// One entry of `items`: `{"<action>": {...}}` with OpenSearch's fields and the item's HTTP status.
pub(crate) fn render_item(item: Item, refresh: Refresh) -> Value {
    let mut fields = Map::new();
    fields.insert("_index".into(), item.index.into());
    fields.insert("_id".into(), item.id.into());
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
            fields.insert("_primary_term".into(), 1.into());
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
