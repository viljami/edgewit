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
    error::OpenSearchError,
    remote::Remote,
};

/// The transport path of the leader index's metadata.
pub const INDEX: &str = "/_cluster_internal/ccr/index";

/// The transport path of a page of the leader index's changes.
pub const CHANGES: &str = "/_cluster_internal/ccr/changes";

/// The permission the leader checks, as the plugin names it; `indices:data/read/*` grants it.
pub const ACTION: &str = "indices:data/read/plugins/replication/changes";

/// How long a leader may take to answer.
const TIMEOUT: Duration = Duration::from_secs(60);

/// What a follower cluster asks a leader node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ask {
    /// The leader index.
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
}

/// A leader node's answer, in `postcard`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Answer {
    /// The index's metadata, as JSON text: it holds mappings `postcard` cannot read back.
    Index(String),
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
    match postcard::from_bytes::<Answer>(&reply) {
        Ok(Answer::Failed { status, body }) => Err(failed(status, &body)),
        Ok(answer) => Ok(answer),
        Err(err) => Err(failed(500, &err.to_string())),
    }
}

/// The transport endpoint of [`INDEX`].
pub async fn index(State(context): State<Arc<Context>>, body: Bytes) -> Response {
    endpoint(&context, &body, false).await
}

/// The transport endpoint of [`CHANGES`].
pub async fn changes(State(context): State<Arc<Context>>, body: Bytes) -> Response {
    endpoint(&context, &body, true).await
}

async fn endpoint(context: &Arc<Context>, body: &[u8], changes: bool) -> Response {
    let Ok(ask) = postcard::from_bytes::<Ask>(body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let answer = match run(context, ask, changes).await {
        Ok(answer) => answer,
        Err(error) => Answer::Failed {
            status: error.status().as_u16(),
            body: error.body().to_string(),
        },
    };
    match postcard::to_allocvec(&answer) {
        Ok(bytes) => bytes.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn run(context: &Arc<Context>, ask: Ask, changes: bool) -> Result<Answer, OpenSearchError> {
    authorize_user(
        context,
        ask.user.as_ref(),
        ACTION,
        &ask.index,
        "Cross-cluster replication",
    )?;
    let engine = Arc::clone(&context.engine);
    let answer = tokio::task::spawn_blocking(move || {
        if changes {
            read_changes(&engine, &ask)
        } else {
            read_index(&engine, &ask.index)
        }
    })
    .await;
    match answer {
        Ok(answer) => answer.map_err(OpenSearchError::from),
        Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
    }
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

fn read_changes(engine: &Engine, ask: &Ask) -> Result<Answer, IndexError> {
    let (_, page) = engine.changes(&ask.index, ask.since.as_deref(), ask.size)?;
    let changes = page
        .changes
        .into_iter()
        .map(|change| Change {
            id: change.record.id,
            source: match change.record.op {
                Op::Index => change.record.source,
                Op::Delete => None,
            },
        })
        .collect();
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
