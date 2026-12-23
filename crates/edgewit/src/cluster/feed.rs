//! The change feed in a cluster (ADR 0074, milestone 4; ADR 0088): any node answers `_changes`, reading each shard
//! from its primary, here or over the transport, and builds the page as one node builds it from its own shards.

use std::{collections::HashSet, sync::Arc, time::Duration};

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
use crate::{
    error::OpenSearchError,
    indices::blocking,
    security::{identity::Identity, restrictions::Reader},
};

/// The transport path of one shard's feed read.
pub const PATH: &str = "/_cluster_internal/feed";

/// The transport path of one shard's feed read for a user whose roles restrict the index (ADR 0171). A node too old to
/// know it answers 404, so the read fails rather than run without the restrictions.
pub const PATH_AS: &str = "/_cluster_internal/feed_as";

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

/// A read and the user it runs as.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct AskAs {
    ask: Ask,
    identity: Identity,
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
    /// A read as a restricted user: `hidden` are the `_seq_no`s of the changes the user may not see.
    ReadAs {
        changes: Vec<Change>,
        hidden: Vec<u64>,
        more: bool,
        visible: u64,
    },
}

/// The first `size` changes of the index `name` since the cursor `since` as `reader` may read them, over the cluster,
/// and the index.
///
/// # Errors
///
/// Those of [`Engine::changes`], a document-level security query that does not parse, and 503 for a shard without a started primary.
pub async fn changes(
    cluster: &Cluster,
    engine: &Arc<Engine>,
    name: &str,
    since: Option<&str>,
    size: usize,
    reader: &Reader,
) -> Result<(IndexMeta, Page), Response> {
    let (meta, cursor) = {
        let (engine, name, since) = (
            Arc::clone(engine),
            name.to_owned(),
            since.map(str::to_owned),
        );
        blocking(move || engine.feed_start(&name, since.as_deref())).await?
    };
    let restriction = reader.restriction(&meta).map_err(OpenSearchError::from)?;
    let identity = restriction
        .as_ref()
        .and_then(|_| Identity::restricted(reader));
    let state = cluster.state();
    let mut feeds = Vec::with_capacity(cursor.0.len());
    for (number, position) in (0_u32..).zip(&cursor.0) {
        let feed = match state.shard(&meta.uuid, number) {
            ShardState::Started(member) if member.id == cluster.local.id => {
                let (engine, meta, at) = (Arc::clone(engine), meta.clone(), (*position, size));
                let restriction = restriction.clone();
                blocking(move || engine.shard_feed(&meta, number, at, restriction.as_ref())).await?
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
                read_remote(cluster, member, ask, identity.clone()).await?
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

/// Reads one shard on `member`, as `identity` when its roles restrict the index.
async fn read_remote(
    cluster: &Cluster,
    member: &Member,
    ask: Ask,
    identity: Option<Identity>,
) -> Result<Feed, Response> {
    let failed = |reason: String| -> Response {
        OpenSearchError::from(IndexError::from(std::io::Error::other(reason))).into()
    };
    let (path, body) = match identity {
        Some(identity) => (PATH_AS, postcard::to_allocvec(&AskAs { ask, identity })),
        None => (PATH, postcard::to_allocvec(&ask)),
    };
    let body = body.map_err(|err| failed(err.to_string()))?;
    let headers = HeaderMap::new();
    let reply = cluster.client.send(
        &member.transport,
        Method::POST,
        path,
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
            hidden: HashSet::new(),
            more,
            visible,
        })),
        Answer::ReadAs {
            changes,
            hidden,
            more,
            visible,
        } => Ok(Feed::Read(ShardRead {
            records: changes.into_iter().map(record).collect(),
            hidden: hidden.into_iter().collect(),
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
    match postcard::from_bytes::<Ask>(&body) {
        Ok(ask) => answer(&context, ask, None).await,
        Err(_) => StatusCode::BAD_REQUEST.into_response(),
    }
}

/// The transport endpoint: [`endpoint`] for a restricted user, whose restrictions this node rebuilds.
pub async fn endpoint_as(State(context): State<Arc<Context>>, body: Bytes) -> Response {
    let Ok(AskAs { ask, identity }) = postcard::from_bytes::<AskAs>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // Without the security layer the user's restrictions cannot be rebuilt: the read is refused, never run in full.
    let Some(layer) = context.cluster.security.get() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let reader = Reader::of(identity.subject(layer));
    answer(&context, ask, Some(reader)).await
}

async fn answer(context: &Context, ask: Ask, reader: Option<Reader>) -> Response {
    let engine = Arc::clone(&context.engine);
    let restricted = reader.is_some();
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
        let restriction = reader.unwrap_or_default().restriction(&meta)?;
        engine.shard_feed(
            &meta,
            ask.number,
            (position, ask.size),
            restriction.as_ref(),
        )
    })
    .await;
    let answer = match read {
        Ok(Feed::Read(read)) => {
            let (more, visible) = (read.more, read.visible);
            let changes = read.records.into_iter().map(change).collect();
            if restricted {
                Answer::ReadAs {
                    changes,
                    hidden: read.hidden.into_iter().collect(),
                    more,
                    visible,
                }
            } else {
                Answer::Read {
                    changes,
                    more,
                    visible,
                }
            }
        }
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

fn change(record: Record) -> Change {
    Change {
        seq_no: record.seq_no,
        delete: record.op == Op::Delete,
        id: record.id,
        version: record.version,
        source: record.source,
        routing: record.routing,
    }
}
