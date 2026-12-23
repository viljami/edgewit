//! The change feed in a cluster (ADR 0074, milestone 4; ADR 0088): any node answers `_changes`, reading each shard
//! from its primary, here or over the transport, and builds the page as one node builds it from its own shards.

use std::{sync::Arc, time::Duration};

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_cluster::{Member, state::ShardState};
use edgewit_core::{
    catalog::IndexMeta,
    changes::{self, Page, Position, ShardRead},
    engine::Engine,
    error::IndexError,
    shard::Feed,
    wal::{Op, Record},
};
use serde::{Deserialize, Serialize};

use super::{Cluster, route::Context};
use crate::{error::OpenSearchError, indices::blocking};

/// The transport path of one shard's feed read.
pub const PATH: &str = "/_cluster_internal/feed";

/// How long a node may take to read its shard.
const TIMEOUT: Duration = Duration::from_secs(60);

/// A read of shard `number` of index `name` (whose uuid is `uuid`) from a position.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Ask {
    name: String,
    uuid: String,
    number: u32,
    seq_no: u64,
    horizon: Option<u64>,
    size: usize,
}

/// One change, as the transport carries it: [`Record`] leaves out a missing source, which `postcard` cannot read.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Change {
    seq_no: u64,
    delete: bool,
    id: String,
    version: u64,
    source: Option<String>,
    routing: Option<String>,
}

/// A node's answer, in `postcard`.
#[derive(Debug, Clone, Serialize, Deserialize)]
enum Answer {
    Read {
        changes: Vec<Change>,
        more: bool,
        visible: u64,
    },
    Expired {
        oldest: u64,
    },
    Past {
        next: u64,
    },
    Failed {
        status: u16,
        body: String,
    },
}

/// The first `size` changes of the index `name` since the cursor `since`, over the cluster, and the index.
///
/// # Errors
///
/// Those of [`Engine::changes`], and 503 for a shard without a started primary.
pub async fn changes(
    cluster: &Cluster,
    engine: &Arc<Engine>,
    name: &str,
    since: Option<&str>,
    size: usize,
) -> Result<(IndexMeta, Page), Response> {
    let (meta, cursor) = {
        let (engine, name, since) = (
            Arc::clone(engine),
            name.to_owned(),
            since.map(str::to_owned),
        );
        blocking(move || engine.feed_start(&name, since.as_deref())).await?
    };
    let state = cluster.state();
    let mut feeds = Vec::with_capacity(cursor.0.len());
    for (number, position) in (0_u32..).zip(&cursor.0) {
        let feed = match state.shard(&meta.uuid, number) {
            ShardState::Started(member) if member.id == cluster.local.id => {
                let (engine, meta, position) = (Arc::clone(engine), meta.clone(), *position);
                blocking(move || engine.shard_feed(&meta, number, position, size)).await?
            }
            ShardState::Started(member) => {
                let ask = Ask {
                    name: meta.name.clone(),
                    uuid: meta.uuid.clone(),
                    number,
                    seq_no: position.seq_no,
                    horizon: position.horizon,
                    size,
                };
                read_remote(cluster, member, &ask).await?
            }
            ShardState::Initializing(_) | ShardState::Unassigned => {
                return Err(OpenSearchError::from(IndexError::shard_unavailable(
                    &meta.name, number,
                ))
                .into());
            }
        };
        feeds.push(feed);
    }
    let page =
        changes::assemble(&meta.name, &cursor, feeds, size).map_err(OpenSearchError::from)?;
    Ok((meta, page))
}

/// Reads one shard on `member`.
async fn read_remote(cluster: &Cluster, member: &Member, ask: &Ask) -> Result<Feed, Response> {
    let failed = |reason: String| -> Response {
        OpenSearchError::from(IndexError::from(std::io::Error::other(reason))).into()
    };
    let body = postcard::to_allocvec(ask).map_err(|err| failed(err.to_string()))?;
    let headers = HeaderMap::new();
    let reply = cluster.client.send(
        &member.transport,
        Method::POST,
        PATH,
        &headers,
        Bytes::from(body),
        TIMEOUT,
    );
    let reply = cluster
        .unless_gone(&member.id, reply)
        .await
        .map_err(|err| failed(err.to_string()))?;
    if !reply.status.is_success() {
        return Err(failed(String::from_utf8_lossy(&reply.body).into_owned()));
    }
    match postcard::from_bytes::<Answer>(&reply.body).map_err(|err| failed(err.to_string()))? {
        Answer::Read {
            changes,
            more,
            visible,
        } => Ok(Feed::Read(ShardRead {
            records: changes.into_iter().map(record).collect(),
            more,
            visible,
        })),
        Answer::Expired { oldest } => Ok(Feed::Expired { oldest }),
        Answer::Past { next } => Ok(Feed::Past { next }),
        Answer::Failed { status, body } => Err(crate::ccr::leader::failed(status, &body)),
    }
}

fn record(change: Change) -> Record {
    Record {
        seq_no: change.seq_no,
        op: if change.delete { Op::Delete } else { Op::Index },
        id: change.id,
        version: change.version,
        source: change.source,
        routing: change.routing,
    }
}

/// The transport endpoint: a read of this node's copy of one shard.
pub async fn endpoint(State(context): State<Arc<Context>>, body: Bytes) -> Response {
    let Ok(ask) = postcard::from_bytes::<Ask>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let engine = Arc::clone(&context.engine);
    let read = blocking(move || {
        let meta = engine
            .catalog()
            .get(&ask.name)
            .filter(|meta| meta.uuid == ask.uuid)
            .ok_or_else(|| IndexError::not_found(&ask.name))?;
        let position = Position {
            seq_no: ask.seq_no,
            horizon: ask.horizon,
        };
        engine.shard_feed(&meta, ask.number, position, ask.size)
    })
    .await;
    let answer = match read {
        Ok(Feed::Read(read)) => Answer::Read {
            changes: read
                .records
                .into_iter()
                .map(|record| Change {
                    seq_no: record.seq_no,
                    delete: record.op == Op::Delete,
                    id: record.id,
                    version: record.version,
                    source: record.source,
                    routing: record.routing,
                })
                .collect(),
            more: read.more,
            visible: read.visible,
        },
        Ok(Feed::Expired { oldest }) => Answer::Expired { oldest },
        Ok(Feed::Past { next }) => Answer::Past { next },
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
