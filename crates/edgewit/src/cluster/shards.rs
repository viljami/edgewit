//! The documents and size of every shard copy in a cluster (ADR 0022), for `_cat/shards` and `_cat/indices`: each
//! data node reports its own copies over the transport, and the coordinating node joins the answers with the
//! allocation.

use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::State,
    response::{IntoResponse, Response},
    routing::post,
};
use edgewit_cluster::Member;
use edgewit_core::{engine::Engine, error::IndexError, index_stats, shard::Shard};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::{Cluster, route::Context};
use crate::indices::blocking;

pub mod pinned;
pub mod segments;

/// The transport path a node answers with its own shards.
pub const PATH: &str = "/_cluster_internal/shards";

/// What a node answers about its own shards.
pub fn routes() -> Router<Arc<Context>> {
    Router::new()
        .route(PATH, post(endpoint))
        .route(COUNTERS, post(counters_endpoint))
        .route(segments::PATH, post(segments::endpoint))
        .route(pinned::PATH, post(pinned::endpoint))
}

/// How long a node may take to report its shards.
const TIMEOUT: Duration = Duration::from_secs(10);

/// What a shard copy holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Figures {
    pub docs: u64,
    /// Deleted documents still on disk. A node older than the field leaves it out.
    #[serde(default)]
    pub deleted: u64,
    pub bytes: u64,
}

impl Figures {
    #[must_use]
    pub fn of(shard: &Shard) -> Self {
        let searcher = shard.searcher();
        let segments = searcher.segment_readers().iter();
        Self {
            docs: searcher.num_docs(),
            deleted: segments.map(|s| u64::from(s.num_deleted_docs())).sum(),
            bytes: shard.size_on_disk(),
        }
    }
}

impl std::iter::Sum for Figures {
    fn sum<I: Iterator<Item = Self>>(all: I) -> Self {
        all.fold(Self::default(), |sum, one| Self {
            docs: sum.docs + one.docs,
            deleted: sum.deleted + one.deleted,
            bytes: sum.bytes + one.bytes,
        })
    }
}

/// The figures by index uuid, shard number and node id.
pub type Stats = HashMap<(String, u32, String), Figures>;

/// One shard copy on one node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShardStat {
    pub node: String,
    pub uuid: String,
    pub shard: u32,
    #[serde(flatten)]
    pub figures: Figures,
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
            figures: Figures::of(&shard),
        })
        .collect())
}

/// What the other live nodes that are `asked` list at the transport path `path`. A node that does not answer leaves its part out.
async fn reported<T: DeserializeOwned>(
    cluster: &Cluster,
    path: &str,
    asked: impl Fn(&Member) -> bool,
) -> Vec<T> {
    let state = cluster.state();
    let asked = state
        .live_members()
        .filter(|member| asked(member) && member.id != cluster.local.id)
        .map(|member| {
            let list = cluster
                .client
                .post_json::<_, Vec<T>>(&member.transport, path, &(), TIMEOUT);
            cluster.unless_gone(&member.id, list)
        });
    let mut all = Vec::new();
    for answer in futures_util::future::join_all(asked).await {
        match answer {
            Ok(more) => all.extend(more),
            Err(err) => tracing::debug!("a node did not report its shards: {err}"),
        }
    }
    all
}

/// The figures of every shard copy the live data nodes report, by index uuid, shard number and node id.
/// A node that does not answer leaves its copies out.
///
/// # Errors
///
/// This node cannot read its own shards.
pub async fn gather(cluster: &Cluster, engine: Arc<Engine>) -> Result<Stats, Response> {
    let remote = reported::<ShardStat>(cluster, PATH, Member::is_data);
    let id = cluster.local.id.clone();
    let mut stats = blocking(move || local(&engine, &id))
        .await
        .map_err(IntoResponse::into_response)?;
    stats.extend(remote.await);
    Ok(stats
        .into_iter()
        .map(|stat| ((stat.uuid, stat.shard, stat.node), stat.figures))
        .collect())
}

/// The statistics of a shard copy on a node, as `_stats` shows them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Counted {
    pub node: String,
    pub uuid: String,
    pub shard: u32,
    pub stats: Value,
}

/// The transport path a node answers with the statistics of its own shards.
pub const COUNTERS: &str = "/_cluster_internal/shards/counters";

fn local_counters(engine: &Engine, node: &str) -> Result<Vec<Counted>, IndexError> {
    let copies = engine.local_copies()?.into_iter();
    let counted = copies.map(|target| Counted {
        node: node.to_owned(),
        uuid: target.0.uuid.clone(),
        shard: target.1.number(),
        stats: index_stats::of_copy(engine, &target),
    });
    Ok(counted.collect())
}

/// The statistics of every shard copy that this node, `node` without a cluster, and the other data nodes of its cluster report. A node
/// that does not answer leaves its copies out.
///
/// # Errors
///
/// This node cannot read its own shards.
pub async fn counters(
    cluster: Option<&Cluster>,
    engine: Arc<Engine>,
    node: &str,
) -> Result<Vec<Counted>, Response> {
    let node = cluster.map_or(node, |cluster| &cluster.local.id).to_owned();
    let own = blocking(move || local_counters(&engine, &node));
    let Some(cluster) = cluster else {
        return own.await.map_err(IntoResponse::into_response);
    };
    let others = reported::<Counted>(cluster, COUNTERS, Member::is_data);
    let (own, others) = tokio::join!(own, others);
    let mut all = own.map_err(IntoResponse::into_response)?;
    all.extend(others);
    Ok(all)
}

/// The transport endpoint: the statistics of this node's shard copies.
pub async fn counters_endpoint(State(context): State<Arc<Context>>) -> Response {
    let engine = Arc::clone(&context.engine);
    let id = context.cluster.local.id.clone();
    match blocking(move || local_counters(&engine, &id)).await {
        Ok(all) => Json(all).into_response(),
        Err(err) => err.into_response(),
    }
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
