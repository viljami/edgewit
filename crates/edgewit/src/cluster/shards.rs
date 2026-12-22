//! The documents and size of every shard copy in a cluster (ADR 0022), for `_cat/shards` and `_cat/indices`: each
//! data node reports its own copies over the transport, and the coordinating node joins the answers with the
//! allocation.

use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::{
    Json,
    extract::State,
    response::{IntoResponse, Response},
};
use edgewit_core::engine::Engine;
use serde::{Deserialize, Serialize};

use super::{Cluster, route::Context};
use crate::indices::blocking;

/// The transport path a node answers with its own shards.
pub const PATH: &str = "/_cluster_internal/shards";

/// How long a node may take to report its shards.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Documents and bytes by index uuid, shard number and node id.
pub type Stats = HashMap<(String, u32, String), (u64, u64)>;

/// One shard copy on one node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShardStat {
    pub node: String,
    pub uuid: String,
    pub shard: u32,
    pub docs: u64,
    pub bytes: u64,
}

/// The shard copies this node (`node`, its id) holds.
///
/// # Errors
///
/// A copy cannot be opened.
pub fn local(
    engine: &Engine,
    node: &str,
) -> Result<Vec<ShardStat>, edgewit_core::error::IndexError> {
    Ok(engine
        .local_copies()?
        .into_iter()
        .map(|(meta, shard)| ShardStat {
            node: node.to_owned(),
            uuid: meta.uuid,
            shard: shard.number(),
            docs: shard.searcher().num_docs(),
            bytes: shard.size_on_disk(),
        })
        .collect())
}

/// The documents and bytes of every shard copy the live data nodes report, by index uuid, shard number and node id.
/// A node that does not answer leaves its copies out.
///
/// # Errors
///
/// This node cannot read its own shards.
pub async fn gather(cluster: &Cluster, engine: Arc<Engine>) -> Result<Stats, Response> {
    let members = cluster.state();
    let remote = members
        .live_members()
        .filter(|member| member.is_data() && member.id != cluster.local.id)
        .map(|member| {
            let stats = cluster.client.post_json::<_, Vec<ShardStat>>(
                &member.transport,
                PATH,
                &(),
                TIMEOUT,
            );
            cluster.unless_gone(&member.id, stats)
        });
    let remote = futures_util::future::join_all(remote);
    let id = cluster.local.id.clone();
    let mut stats = blocking(move || local(&engine, &id))
        .await
        .map_err(IntoResponse::into_response)?;
    for answer in remote.await {
        match answer {
            Ok(more) => stats.extend(more),
            Err(err) => tracing::debug!("a node did not report its shards: {err}"),
        }
    }
    Ok(stats
        .into_iter()
        .map(|stat| ((stat.uuid, stat.shard, stat.node), (stat.docs, stat.bytes)))
        .collect())
}

/// The transport endpoint: this node's shard copies.
pub async fn endpoint(State(context): State<Arc<Context>>) -> Response {
    let engine = Arc::clone(&context.engine);
    let id = context.cluster.local.id.clone();
    match blocking(move || local(&engine, &id)).await {
        Ok(stats) => Json(stats).into_response(),
        Err(err) => err.into_response(),
    }
}
