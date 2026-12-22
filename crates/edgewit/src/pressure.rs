//! `indexing_pressure.memory.limit` (ADR 0120), OpenSearch's indexing pressure: a node counts the body bytes of the
//! document writes it is working on, and answers 429 to a write that would take them past the limit instead of keeping
//! it in memory.
//!
//! A write counts from its headers (its `Content-Length`) until its answer, so one that is refused has written nothing.
//! A body without a length (chunked) counts as it arrives.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use axum::{
    Router,
    body::{Body, BodyDataStream},
    extract::{Request, State},
    http::{Method, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::error::{ErrorKind, IndexError};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};

use crate::{error::OpenSearchError, memory};

/// The setting's name, as in OpenSearch.
pub const SETTING: &str = "indexing_pressure.memory.limit";

/// OpenSearch's default: a tenth of the node's memory.
pub const DEFAULT: &str = "10%";

/// The document writes this node is working on for its clients.
#[derive(Debug)]
pub struct Pressure {
    /// The limit as the configuration gives it.
    configured: String,
    limit: u64,
    counts: Mutex<Counts>,
}

#[derive(Debug, Default, Clone, Copy)]
struct Counts {
    /// The body bytes of the writes in flight.
    current: u64,
    /// Those of every write since the node started.
    total: u64,
    rejections: u64,
}

impl Default for Pressure {
    fn default() -> Self {
        Self::new(DEFAULT)
    }
}

impl Pressure {
    /// The limit `configured`: a percentage of the node's memory or a byte size. There is none when the node's memory
    /// cannot be read.
    #[must_use]
    pub fn new(configured: &str) -> Self {
        let limit = match memory::total() {
            Some(total) => memory::share(configured, total),
            None if configured.trim().ends_with('%') => None,
            None => memory::share(configured, 0),
        };
        Self {
            configured: configured.to_owned(),
            limit: limit.unwrap_or(u64::MAX),
            counts: Mutex::default(),
        }
    }

    /// The limit as the configuration gives it.
    #[must_use]
    pub fn configured(&self) -> &str {
        &self.configured
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, Counts> {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What `_nodes/stats` shows. Only the node a client asked counts a write, so nothing is `primary` or `replica`.
    #[must_use]
    pub fn stats(&self) -> Value {
        let counts = *self.counts();
        let shown = |bytes: u64| {
            json!({
                "combined_coordinating_and_primary_in_bytes": bytes,
                "coordinating_in_bytes": bytes,
                "primary_in_bytes": 0,
                "replica_in_bytes": 0,
                "all_in_bytes": bytes,
            })
        };
        let mut total = shown(counts.total);
        total["coordinating_rejections"] = counts.rejections.into();
        total["primary_rejections"] = 0.into();
        total["replica_rejections"] = 0.into();
        json!({"memory": {
            "current": shown(counts.current),
            "total": total,
            "limit_in_bytes": self.limit,
        }})
    }
}

/// The bytes one write counts for, given back when it is dropped.
struct Held {
    pressure: Arc<Pressure>,
    bytes: Mutex<u64>,
}

impl Held {
    fn new(pressure: Arc<Pressure>) -> Self {
        Self {
            pressure,
            bytes: Mutex::default(),
        }
    }

    /// Counts `bytes` more.
    ///
    /// # Errors
    ///
    /// OpenSearch's `rejected_execution_exception` when the node's writes would pass the limit; they are not counted
    /// then.
    fn add(&self, bytes: u64) -> Result<(), IndexError> {
        let limit = self.pressure.limit;
        let mut counts = self.pressure.counts();
        let before = counts.current;
        if before.saturating_add(bytes) > limit {
            counts.rejections += 1;
            return Err(IndexError::of(
                ErrorKind::RejectedExecutionException,
                format!(
                    "rejected execution of coordinating operation [coordinating_and_primary_bytes={before}, \
                     replica_bytes=0, all_bytes={before}, coordinating_operation_bytes={bytes}, \
                     max_coordinating_and_primary_bytes={limit}]"
                ),
            ));
        }
        counts.current += bytes;
        counts.total = counts.total.saturating_add(bytes);
        *self.bytes.lock().unwrap_or_else(PoisonError::into_inner) += bytes;
        Ok(())
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let bytes = *self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        self.pressure.counts().current -= bytes;
    }
}

/// `router` refusing document writes past the limit of `pressure`.
pub fn layer(router: Router, pressure: Arc<Pressure>) -> Router {
    router.layer(middleware::from_fn_with_state(pressure, limit))
}

async fn limit(State(pressure): State<Arc<Pressure>>, request: Request, next: Next) -> Response {
    if !is_write(request.method(), request.uri().path()) {
        return next.run(request).await;
    }
    let held = Arc::new(Held::new(pressure));
    let declared = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok()?.parse().ok());
    if let Some(length) = declared {
        return match held.add(length) {
            Ok(()) => next.run(request).await,
            Err(refused) => {
                discard(&mut request.into_body().into_data_stream()).await;
                OpenSearchError::from(refused).into_response()
            }
        };
    }
    let refusal = Arc::new(OnceLock::new());
    let request = request.map(|body| counted(body, Arc::clone(&held), Arc::clone(&refusal)));
    let response = next.run(request).await;
    // Whatever the handler made of the body that broke off.
    match refusal.get() {
        Some(refused) => OpenSearchError::from(refused.clone()).into_response(),
        None => response,
    }
}

/// `body`, counted on `held` as it arrives. Past the limit it breaks off, and `refusal` holds why.
fn counted(body: Body, held: Arc<Held>, refusal: Arc<OnceLock<IndexError>>) -> Body {
    Body::from_stream(stream::try_unfold(
        (body.into_data_stream(), held, refusal),
        |(mut chunks, held, refusal)| async move {
            let Some(chunk) = chunks.next().await.transpose()? else {
                return Ok(None);
            };
            if let Err(refused) = held.add(u64::try_from(chunk.len()).unwrap_or(u64::MAX)) {
                discard(&mut chunks).await;
                let reason = refused.reason.clone();
                let _ = refusal.set(refused);
                return Err(axum::Error::new(std::io::Error::other(reason)));
            }
            Ok(Some((chunk, (chunks, held, refusal))))
        },
    ))
}

/// Reads the rest of a refused body without keeping it: a client that is still sending would see a closed connection
/// instead of the answer.
async fn discard(chunks: &mut BodyDataStream) {
    while let Some(Ok(_)) = chunks.next().await {}
}

/// Whether a request writes documents its body holds: `_bulk`, or `_doc`, `_create` or `_update` in an index.
fn is_write(method: &Method, path: &str) -> bool {
    if !matches!(*method, Method::PUT | Method::POST) {
        return false;
    }
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    matches!(
        parts[..],
        ["_bulk"] | [_, "_bulk" | "_doc"] | [_, "_doc" | "_create" | "_update", _]
    )
}

#[cfg(test)]
mod tests;
