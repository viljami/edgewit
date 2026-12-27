//! `POST|PUT /_bulk/stream` and `/{index}/_bulk/stream` (ADR 0403): a `_bulk` without an end. The operations are written while
//! the client still sends others, and each batch is answered as soon as it is written, on the same connection.
//!
//! A batch is a request to the cluster's own `_bulk`, so its operations find their shards, pipelines and permissions there.
//! The next chunk is read once the batch before it is answered: a client that sends faster waits on TCP flow control.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/bulk-streaming/>

use std::{convert::Infallible, time::Duration};

use axum::{
    Extension, Router,
    body::{Body, BodyDataStream, Bytes, to_bytes},
    extract::{Path, Query, Request, State},
    http::{Extensions, HeaderMap, HeaderValue, Method, Uri, header},
    response::{IntoResponse, Response},
};
use futures_util::{StreamExt, stream};
use tokio::time::{Instant, timeout_at};
use tower::ServiceExt as _;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{BATCH_BYTES, check};
use crate::{
    documented, error::OpenSearchError, internal::as_subject, opaque_id, params,
    pressure::FromClient, security::Caller, state::AppState,
};

mod gathered;

use gathered::Gathered;

/// How many operations are written together at least, and how long they wait for others.
const SIZE: &str = "batch_size";
const INTERVAL: &str = "batch_interval";

/// Between two answers.
const END: &[u8] = b"\r\n";

type Parameters = Query<Vec<(String, String)>>;

/// The routes of bulk requests that stay open.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    let methods = &[Method::PUT, Method::POST];
    router
        .routes(documented(methods, routes!(put_all, post_all)))
        .routes(documented(methods, routes!(put, post)))
}

/// Handles `POST /_bulk/stream`: each action names its index.
///
/// # Errors
///
/// OpenSearch's 400 for a parameter that it refuses. A batch that is refused later is the last answer of a 200.
#[utoipa::path(
    post,
    path = "/_bulk/stream",
    request_body(content = String, content_type = "application/x-ndjson", description = "Action and source lines, in chunks."),
    responses((status = 200, description = "The answer of `_bulk` for each batch, one after the other."))
)]
pub async fn post_all(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    query: Parameters,
    request: Request,
) -> Result<Response, Response> {
    run(&state, caller.as_deref(), None, &query, request)
}

/// Handles `PUT /_bulk/stream`, the same as `POST`.
///
/// # Errors
///
/// Those of `POST /_bulk/stream`.
#[utoipa::path(
    put,
    path = "/_bulk/stream",
    request_body(content = String, content_type = "application/x-ndjson", description = "Action and source lines, in chunks."),
    responses((status = 200, description = "The answer of `_bulk` for each batch, one after the other."))
)]
pub async fn put_all(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    query: Parameters,
    request: Request,
) -> Result<Response, Response> {
    run(&state, caller.as_deref(), None, &query, request)
}

/// Handles `POST /{index}/_bulk/stream`: actions without `_index` write to `index`.
///
/// # Errors
///
/// Those of `POST /_bulk/stream`.
#[utoipa::path(
    post,
    path = "/{index}/_bulk/stream",
    params(("index" = String, Path, description = "The index for actions that name none.")),
    request_body(content = String, content_type = "application/x-ndjson", description = "Action and source lines, in chunks."),
    responses((status = 200, description = "The answer of `_bulk` for each batch, one after the other."))
)]
pub async fn post(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    query: Parameters,
    request: Request,
) -> Result<Response, Response> {
    run(&state, caller.as_deref(), Some(&index), &query, request)
}

/// Handles `PUT /{index}/_bulk/stream`, the same as `POST`.
///
/// # Errors
///
/// Those of `POST /_bulk/stream`.
#[utoipa::path(
    put,
    path = "/{index}/_bulk/stream",
    params(("index" = String, Path, description = "The index for actions that name none.")),
    request_body(content = String, content_type = "application/x-ndjson", description = "Action and source lines, in chunks."),
    responses((status = 200, description = "The answer of `_bulk` for each batch, one after the other."))
)]
pub async fn put(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    query: Parameters,
    request: Request,
) -> Result<Response, Response> {
    run(&state, caller.as_deref(), Some(&index), &query, request)
}

/// Whether `path` is one of a stream: its body and its answer have no end that a layer could wait for.
pub(crate) fn is_stream(path: &str) -> bool {
    let path = path.trim_matches('/');
    path == "_bulk/stream"
        || path
            .split_once('/')
            .is_some_and(|(_, rest)| rest == "_bulk/stream")
}

fn run(
    state: &AppState,
    caller: Option<&Caller>,
    index: Option<&str>,
    query: &[(String, String)],
    request: Request,
) -> Result<Response, Response> {
    let when = When::parse(query)?;
    // Those of the layers that pass a stream by are of `_bulk`, too.
    let of_layers = [SIZE, INTERVAL, "filter_path"];
    let of_bulk: Vec<_> = query
        .iter()
        .filter(|(name, _)| !of_layers.contains(&name.as_str()))
        .cloned()
        .collect();
    check(request.method(), index, request.uri(), &of_bulk)?;
    let subject = caller.map(|caller| &caller.0);
    let (api, extensions) = state
        .node
        .api
        .get()
        .and_then(|api| as_subject(&state.node, &api, subject))
        .map_err(OpenSearchError::from)?;
    let (parts, body) = request.into_parts();
    let batches = Batches {
        body: body.into_data_stream(),
        gathered: Gathered::default(),
        longest: state.node.max_content_length,
        when,
        due: None,
        is_over: false,
        bulk: Bulk {
            api,
            extensions,
            uri: of_bulk_itself(&parts.uri),
            headers: opaque_id::headers(),
            state: state.clone(),
        },
    };
    let answers = stream::unfold(batches, |mut batches| async move {
        let answer = batches.next().await?;
        Some((Ok::<_, Infallible>(answer), batches))
    });
    let kind = [(header::CONTENT_TYPE, "application/json")];
    Ok((kind, Body::from_stream(answers)).into_response())
}

/// The address of the `_bulk` that writes the batches of a stream at `uri`: `/_bulk` or `/{index}/_bulk`, with its other
/// parameters.
fn of_bulk_itself(uri: &Uri) -> Uri {
    let uri = params::without(uri, &[SIZE, INTERVAL]).unwrap_or_else(|| uri.clone());
    let path = uri.path().trim_end_matches('/').trim_end_matches("/stream");
    let address = match uri.query() {
        Some(query) => format!("{path}?{query}"),
        None => path.to_owned(),
    };
    address.parse().unwrap_or(uri)
}

/// When the operations that have arrived are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct When {
    /// Once there are this many.
    size: usize,
    /// Once the first of them has waited this long.
    interval: Option<Duration>,
}

impl When {
    fn parse(query: &[(String, String)]) -> Result<Self, OpenSearchError> {
        params::time_value(query, INTERVAL)?;
        let given = params::last(query, INTERVAL);
        let interval = given.and_then(params::duration);
        if given.is_some() && interval.is_none_or(|interval| interval.is_zero()) {
            let millis = if interval.is_some() { 0 } else { -1 };
            return Err(OpenSearchError::illegal_argument(format!(
                "The batch_interval value should be non-negative [{millis}ms]."
            )));
        }
        let size = params::int(query, SIZE)?;
        let written = match size {
            Some(size) => usize::try_from(size).unwrap_or_default(),
            // Alone, the interval decides.
            None if interval.is_some() => usize::MAX,
            None => 1,
        };
        if written == 0 {
            let size = size.unwrap_or_default();
            return Err(OpenSearchError::illegal_argument(format!(
                "The batch_size value should be non-negative [{size}]."
            )));
        }
        Ok(Self {
            size: written,
            interval,
        })
    }
}

/// The body of a stream, as the answers to its batches.
struct Batches {
    body: BodyDataStream,
    gathered: Gathered,
    /// How many bytes an operation may have: `limits.max_body_bytes`.
    longest: u64,
    when: When,
    /// When the operations that have arrived are written, however few they are.
    due: Option<Instant>,
    /// Nothing follows: the client has sent all, or a batch was refused.
    is_over: bool,
    bulk: Bulk,
}

impl Batches {
    /// The answer to the next batch; `None` after the last one.
    async fn next(&mut self) -> Option<Bytes> {
        while !self.is_over {
            if self.gathered.unfinished() > self.longest {
                self.is_over = true;
                self.gathered = Gathered::default();
                let refused = OpenSearchError::too_large().into_response();
                return to_bytes(refused.into_body(), usize::MAX).await.ok();
            }
            let is_full = self.gathered.operations() >= self.when.size
                || self.gathered.bytes() >= BATCH_BYTES;
            if is_full || self.is_due().await? {
                return Some(self.write().await);
            }
        }
        // What the client left unfinished is refused by `_bulk`, with its reason.
        let rest = self.gathered.rest();
        if rest.is_empty() {
            return None;
        }
        Some(self.bulk.write(rest).await.0)
    }

    /// Reads on, or finds that the operations that have arrived must not wait any longer. `None` when the client has gone.
    async fn is_due(&mut self) -> Option<bool> {
        let read = match self.due {
            Some(due) => match timeout_at(due, self.body.next()).await {
                Ok(read) => read,
                Err(_) => return Some(true),
            },
            None => self.body.next().await,
        };
        let Some(chunk) = read else {
            self.is_over = true;
            return Some(false);
        };
        self.gathered.chunk(&chunk.ok()?);
        if self.due.is_none() && self.gathered.operations() > 0 {
            self.due = self.when.interval.map(|interval| Instant::now() + interval);
        }
        Some(false)
    }

    async fn write(&mut self) -> Bytes {
        self.due = None;
        let (answer, is_written) = self.bulk.write(self.gathered.take()).await;
        if !is_written {
            self.gathered = Gathered::default();
            self.is_over = true;
        }
        answer
    }
}

/// The cluster's `_bulk`, with the permissions of the stream's user.
struct Bulk {
    api: Router,
    extensions: Extensions,
    uri: Uri,
    headers: HeaderMap,
    state: AppState,
}

impl Bulk {
    /// Writes a batch. The answer, and whether the batch was taken: nothing of a refused one is written.
    async fn write(&self, lines: Bytes) -> (Bytes, bool) {
        let held = self.state.node.pressure.hold();
        let bytes = u64::try_from(lines.len()).unwrap_or(u64::MAX);
        let response = match held.add(bytes) {
            Ok(()) => self.ask(lines).await,
            Err(refused) => OpenSearchError::from(refused).into_response(),
        };
        let is_written = response.status().is_success();
        let answer = to_bytes(response.into_body(), usize::MAX).await;
        let answer = answer.unwrap_or_default();
        if is_written {
            ([&answer, END].concat().into(), true)
        } else {
            (answer, false)
        }
    }

    async fn ask(&self, lines: Bytes) -> Response {
        let length = HeaderValue::from(lines.len());
        let mut request = Request::new(Body::from(lines));
        *request.method_mut() = Method::POST;
        *request.uri_mut() = self.uri.clone();
        let headers = request.headers_mut();
        headers.extend(self.headers.clone());
        headers.insert(header::CONTENT_LENGTH, length);
        let ndjson = HeaderValue::from_static("application/x-ndjson");
        headers.insert(header::CONTENT_TYPE, ndjson);
        request.extensions_mut().extend(self.extensions.clone());
        // It hears of a node that has too much to write, instead of the cluster trying again for it.
        request.extensions_mut().insert(FromClient);
        match self.api.clone().oneshot(request).await {
            Ok(response) => response,
            Err(never) => match never {},
        }
    }
}

#[cfg(test)]
mod tests;
