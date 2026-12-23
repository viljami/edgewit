//! The leader's side of cross-cluster replication (ADR 0087): what a node of the leader cluster answers a follower
//! cluster over the transport. The leader index's metadata, and pages of its change feed (ADR 0074), each checked
//! with the leader's own roles for the user who started the replication.

use std::{sync::Arc, time::Duration};

use axum::{
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use edgewit_core::{engine::Engine, error::IndexError, wal::Op};
use serde::{Deserialize, Serialize};

use crate::{
    cluster::{
        Cluster,
        ccs::{RemoteUser, authorize_user, send},
        route::Context,
    },
    indices::blocking,
    remote::Remote,
    security::restrictions::Reader,
};

/// The transport path of the leader index's metadata.
pub const INDEX: &str = "/_cluster_internal/ccr/index";

/// The transport path of a page of the leader index's changes.
pub const CHANGES: &str = "/_cluster_internal/ccr/changes";

/// The transport path of the leader indices a pattern matches, for the auto-follow rules (ADR 0089).
pub const INDICES: &str = "/_cluster_internal/ccr/indices";

/// The permission the leader checks, as the plugin names it; `indices:data/read/*` grants it.
pub const ACTION: &str = "indices:data/read/plugins/replication/changes";

/// How long a leader may take to answer.
const TIMEOUT: Duration = Duration::from_secs(60);

/// What a follower cluster asks a leader node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ask {
    /// The leader index; for [`INDICES`], a pattern of them.
    pub index: String,
    /// The change feed cursor to read from; `None` from the start.
    pub since: Option<String>,
    /// The most changes to answer.
    pub size: usize,
    pub user: Option<RemoteUser>,
}

/// One change: the document's latest source, or `None` for a delete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub id: String,
    pub source: Option<String>,
    /// The document's custom `routing` (ADR 0097).
    pub routing: Option<String>,
}

/// A leader node's answer, in `postcard`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Answer {
    /// The index's metadata, as JSON text: it holds mappings `postcard` cannot read back.
    Index(String),
    /// The leader indices a pattern matches that the user may replicate.
    Indices(Vec<String>),
    /// A page of the change feed, the cursor after it and the shards' next visible `_seq_no`s, summed.
    Changes {
        changes: Vec<Change>,
        next: String,
        visible: u64,
    },
    /// The error, as the HTTP API renders it.
    Failed { status: u16, body: String },
}

/// Asks a node of `remote` at `path`.
///
/// # Errors
///
/// The leader's error, or `connect_transport_exception` when no node answers.
pub async fn ask(
    cluster: &Cluster,
    remote: &Remote,
    path: &str,
    ask: &Ask,
) -> Result<Answer, Response> {
    let body = postcard::to_allocvec(ask).map_err(|err| failed(500, &err.to_string()))?;
    let reply = send(cluster, remote, path, body, TIMEOUT).await?;
    match postcard::from_bytes::<Answer>(&reply.body) {
        Ok(Answer::Failed { status, body }) => Err(failed(status, &body)),
        Ok(answer) => Ok(answer),
        Err(err) => Err(failed(500, &err.to_string())),
    }
}

/// The transport endpoint of [`INDEX`].
pub async fn index(State(context): State<Arc<Context>>, body: Bytes) -> Response {
    endpoint(&context, &body, What::Index).await
}

/// The transport endpoint of [`CHANGES`].
pub async fn changes(State(context): State<Arc<Context>>, body: Bytes) -> Response {
    endpoint(&context, &body, What::Changes).await
}

/// The transport endpoint of [`INDICES`].
pub async fn indices(State(context): State<Arc<Context>>, body: Bytes) -> Response {
    endpoint(&context, &body, What::Indices).await
}

/// What a follower cluster asks for.
#[derive(Debug, Clone, Copy)]
enum What {
    Index,
    Changes,
    Indices,
}

async fn endpoint(context: &Arc<Context>, body: &[u8], what: What) -> Response {
    let Ok(ask) = postcard::from_bytes::<Ask>(body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let answer = match run(context, ask, what).await {
        Ok(answer) => answer,
        Err(response) => {
            let status = response.status().as_u16();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap_or_default();
            Answer::Failed {
                status,
                body: String::from_utf8_lossy(&bytes).into_owned(),
            }
        }
    };
    match postcard::to_allocvec(&answer) {
        Ok(bytes) => bytes.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn run(context: &Arc<Context>, ask: Ask, what: What) -> Result<Answer, Response> {
    if let What::Indices = what {
        return Ok(Answer::Indices(matching(context, &ask)));
    }
    authorize_user(
        context,
        ask.user.as_ref(),
        ACTION,
        &ask.index,
        "Cross-cluster replication",
    )?;
    if let What::Changes = what {
        return read_changes(context, &ask).await;
    }
    let engine = Arc::clone(&context.engine);
    Ok(blocking(move || read_index(&engine, &ask.index)).await?)
}

/// The indices `ask.index` matches that `ask.user` may replicate.
fn matching(context: &Context, ask: &Ask) -> Vec<String> {
    let names = context
        .engine
        .catalog()
        .resolve(&ask.index)
        .unwrap_or_default();
    names
        .into_iter()
        .filter(|name| {
            authorize_user(context, ask.user.as_ref(), ACTION, name, "Auto-follow").is_ok()
        })
        .collect()
}

fn read_index(engine: &Engine, name: &str) -> Result<Answer, IndexError> {
    let catalog = engine.catalog();
    let meta = catalog
        .single_index(name)
        .ok()
        .and_then(|name| catalog.get(&name))
        .ok_or_else(|| IndexError::not_found(name))?;
    let text = serde_json::to_string(&meta).map_err(std::io::Error::other)?;
    Ok(Answer::Index(text))
}

/// A page of the leader index's changes, each shard read from its primary (ADR 0088).
async fn read_changes(context: &Context, ask: &Ask) -> Result<Answer, Response> {
    let started = std::time::Instant::now();
    let (meta, page) = crate::cluster::feed::changes(
        &context.cluster,
        &context.engine,
        &ask.index,
        ask.since.as_deref(),
        ask.size,
        // The user's roles were checked to restrict nothing.
        &Reader::default(),
    )
    .await?;
    let changes = page
        .changes
        .into_iter()
        .map(|change| Change {
            id: change.record.id,
            routing: change.record.routing,
            source: match change.record.op {
                Op::Index => change.record.source,
                Op::Delete => None,
            },
        })
        .collect::<Vec<Change>>();
    let bytes = changes
        .iter()
        .map(|change| change.source.as_ref().map_or(0, String::len) as u64)
        .sum();
    let lead = crate::ccr::stats::Lead {
        read: changes.len() as u64,
        bytes,
        millis: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    };
    context.cluster.replication.lead(&meta.name, lead);
    Ok(Answer::Changes {
        changes,
        next: page.next.to_string(),
        visible: page.visible,
    })
}

/// An error response with `status` and the rendered error `body`.
#[must_use]
pub fn failed(status: u16, body: &str) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (
        status,
        [(
            axum::http::header::CONTENT_TYPE,
            "application/json; charset=UTF-8",
        )],
        body.to_owned(),
    )
        .into_response()
}
