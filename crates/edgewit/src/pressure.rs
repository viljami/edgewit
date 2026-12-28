//! `indexing_pressure.memory.limit` (ADR 0120), OpenSearch's indexing pressure: a node counts the body bytes of the
//! document writes it is working on, and answers 429 to a write that would take them past the limit instead of keeping
//! it in memory.
//!
//! A write counts from its headers (its `Content-Length`) until its answer, so one that is refused has written nothing.
//! A body without a length (chunked) counts as it arrives. What a pipeline splits its documents into counts too.
//!
//! In a cluster a write counts on the node its client asked (`coordinating`) and again on the node that holds its
//! shard's primary, when that is another one (`primary`, ADR 0131). A replica never refuses what its primary accepted.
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

use crate::{cluster::STATE_VERSION, error::OpenSearchError, memory};

/// The setting's name, as in OpenSearch.
pub const SETTING: &str = "indexing_pressure.memory.limit";

/// OpenSearch's default: a tenth of the node's memory.
pub const DEFAULT: &str = "10%";

/// Which part of a write a node counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// A client sent it to this node.
    Coordinating,
    /// Another node sent it, because this one holds the primary.
    Primary,
}

impl Stage {
    const fn name(self) -> &'static str {
        match self {
            Self::Coordinating => "coordinating",
            Self::Primary => "primary",
        }
    }
}

/// On a request that counts as `coordinating`: its client gets the 429 of a node that refuses a part of it. Edgewit's
/// own writes have no client to send them again, and are not marked.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FromClient;

/// The document writes this node is working on.
#[derive(Debug)]
pub struct Pressure {
    /// The limit as the configuration gives it.
    configured: String,
    limit: u64,
    counts: Mutex<Both>,
}

/// The counts of each [`Stage`].
#[derive(Debug, Default, Clone, Copy)]
struct Both {
    coordinating: Counts,
    primary: Counts,
}

impl Both {
    const fn of(&mut self, stage: Stage) -> &mut Counts {
        match stage {
            Stage::Coordinating => &mut self.coordinating,
            Stage::Primary => &mut self.primary,
        }
    }

    const fn current(&self) -> u64 {
        self.coordinating.current + self.primary.current
    }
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

    /// Counts what a client's request takes beyond its body, once bytes are added to it.
    pub(crate) fn hold(self: &Arc<Self>) -> Held {
        Held::new(Arc::clone(self), Stage::Coordinating)
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, Both> {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What `_nodes/stats` shows. What a node writes as a replica is not counted.
    #[must_use]
    pub fn stats(&self) -> Value {
        let Both {
            coordinating,
            primary,
        } = *self.counts();
        let shown = |coordinating: u64, primary: u64| {
            let both = coordinating.saturating_add(primary);
            json!({
                "combined_coordinating_and_primary_in_bytes": both,
                "coordinating_in_bytes": coordinating,
                "primary_in_bytes": primary,
                "replica_in_bytes": 0,
                "all_in_bytes": both,
            })
        };
        let mut total = shown(coordinating.total, primary.total);
        total["coordinating_rejections"] = coordinating.rejections.into();
        total["primary_rejections"] = primary.rejections.into();
        total["replica_rejections"] = 0.into();
        json!({"memory": {
            "current": shown(coordinating.current, primary.current),
            "total": total,
            "limit_in_bytes": self.limit,
        }})
    }
}

/// The bytes one write counts for, given back when it is dropped. The write's request carries it as an extension.
#[derive(Debug)]
pub(crate) struct Held {
    pressure: Arc<Pressure>,
    stage: Stage,
    bytes: Mutex<u64>,
}

impl Held {
    pub(crate) fn new(pressure: Arc<Pressure>, stage: Stage) -> Self {
        Self {
            pressure,
            stage,
            bytes: Mutex::default(),
        }
    }

    /// How many bytes more it may count now.
    pub(crate) fn free(&self) -> usize {
        let used = self.pressure.counts().current();
        usize::try_from(self.pressure.limit.saturating_sub(used)).unwrap_or(usize::MAX)
    }

    /// Counts `bytes` more. A write of another node that is larger than the limit on its own is let in when this node
    /// works on no other: its client's part of the limit was checked before, and Edgewit's own writes could otherwise
    /// never end.
    ///
    /// # Errors
    ///
    /// OpenSearch's `rejected_execution_exception` when the node's writes would pass the limit; they are not counted
    /// then.
    pub(crate) fn add(&self, bytes: u64) -> Result<(), IndexError> {
        let limit = self.pressure.limit;
        let mut counts = self.pressure.counts();
        let before = counts.current();
        let alone = self.stage == Stage::Primary && before == 0;
        if before.saturating_add(bytes) > limit && !alone {
            counts.of(self.stage).rejections += 1;
            let stage = self.stage.name();
            return Err(IndexError::of(
                ErrorKind::RejectedExecutionException,
                format!(
                    "rejected execution of {stage} operation [coordinating_and_primary_bytes={before}, \
                     replica_bytes=0, all_bytes={before}, {stage}_operation_bytes={bytes}, \
                     max_coordinating_and_primary_bytes={limit}]"
                ),
            ));
        }
        let counts = counts.of(self.stage);
        counts.current += bytes;
        counts.total = counts.total.saturating_add(bytes);
        *self.bytes.lock().unwrap_or_else(PoisonError::into_inner) += bytes;
        Ok(())
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let bytes = *self.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        self.pressure.counts().of(self.stage).current -= bytes;
    }
}

/// `router`, which clients call, refusing document writes past the limit of `pressure`.
pub fn layer(router: Router, pressure: Arc<Pressure>) -> Router {
    router.layer(middleware::from_fn_with_state(
        pressure,
        |State(pressure): State<Arc<Pressure>>, mut request: Request, next: Next| async move {
            request.extensions_mut().insert(FromClient);
            limit(Held::new(pressure, Stage::Coordinating), request, next).await
        },
    ))
}

/// `router`, a node's own API in a cluster, refusing document writes that other nodes send past the limit of
/// `pressure`.
pub fn primary_layer(router: Router, pressure: Arc<Pressure>) -> Router {
    router.layer(middleware::from_fn_with_state(
        pressure,
        |State(pressure): State<Arc<Pressure>>, request: Request, next: Next| async move {
            // Only a request of another node carries its cluster state's version.
            if !request.headers().contains_key(STATE_VERSION) {
                return next.run(request).await;
            }
            limit(Held::new(pressure, Stage::Primary), request, next).await
        },
    ))
}

async fn limit(held: Held, mut request: Request, next: Next) -> Response {
    if !is_write(request.method(), request.uri().path()) {
        return next.run(request).await;
    }
    let held = Arc::new(held);
    request.extensions_mut().insert(Arc::clone(&held));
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
pub(crate) async fn discard(chunks: &mut BodyDataStream) {
    while let Some(Ok(_)) = chunks.next().await {}
}

/// Whether a request writes documents its body holds: `_bulk`, metrics (ADR 0175), or `_doc`, `_create` or `_update`
/// in an index.
fn is_write(method: &Method, path: &str) -> bool {
    if !matches!(*method, Method::PUT | Method::POST) {
        return false;
    }
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    matches!(
        parts[..],
        ["_bulk"]
            | [_, "_bulk" | "_doc"]
            | [_, "_doc" | "_create" | "_update", _]
            | ["_otlp", "v1", "metrics"]
            | [_, "_otlp", "v1", "metrics"]
            | ["_prometheus", "api", "v1", "write"]
            | [_, "_prometheus", "api", "v1", "write"]
    )
}

#[cfg(test)]
mod tests;
