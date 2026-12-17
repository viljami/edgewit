//! The documents and size of every started shard in a cluster (ADR 0022), for `_cat/shards`: each data node reports
//! its own shards over the transport, and the coordinating node joins the answers with the allocation.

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

/// One started shard on one node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShardStat {
    pub uuid: String,
    pub shard: u32,
    pub docs: u64,
    pub bytes: u64,
}

/// The shards this node holds.
///
/// # Errors
///
/// Those of [`Engine::targets`].
pub fn local(engine: &Engine) -> Result<Vec<ShardStat>, edgewit_core::error::IndexError> {
    Ok(engine
        .targets("_all")?
        .into_iter()
        .map(|(meta, shard)| ShardStat {
            uuid: meta.uuid,
            shard: shard.number(),
            docs: shard.searcher().num_docs(),
            bytes: shard.size_on_disk(),
        })
        .collect())
}

/// The documents and bytes of every started shard the live data nodes report, by index uuid and shard number. A
/// node that does not answer leaves its shards out.
///
/// # Errors
///
/// This node cannot read its own shards.
pub async fn gather(
    cluster: &Cluster,
    engine: Arc<Engine>,
) -> Result<HashMap<(String, u32), (u64, u64)>, Response> {
    let members = cluster.state();
    let remote = members
        .live_members()
        .filter(|member| member.is_data() && member.id != cluster.local.id)
        .map(|member| {
            cluster
                .client
                .post_json::<_, Vec<ShardStat>>(&member.transport, PATH, &(), TIMEOUT)
        });
    let remote = futures_util::future::join_all(remote);
    let mut stats = blocking(move || local(&engine))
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
        .map(|stat| ((stat.uuid, stat.shard), (stat.docs, stat.bytes)))
        .collect())
}

/// The transport endpoint: this node's shards.
pub async fn endpoint(State(context): State<Arc<Context>>) -> Response {
    let engine = Arc::clone(&context.engine);
    match blocking(move || local(&engine)).await {
        Ok(stats) => Json(stats).into_response(),
        Err(err) => err.into_response(),
    }
}
