//! `dfs_query_then_fetch` over the nodes of a cluster (ADR 0213): every node first counts what the text of the search
//! scores with on its shards ([`Phase::Count`]), and then scores them with the sums ([`Phase::Score`]).

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use edgewit_core::{engine::Engine, search::statistics::Statistics};
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};

use super::{Plan, ShardAnswer, ShardSearch, ask_node, run_shards, secured};
use crate::{
    cluster::{Cluster, route::Context},
    security::{identity::Identity, restrictions::Reader},
};

/// The first version whose nodes count for each other. With an older node in the cluster each node scores with what
/// its own shards hold.
pub const SINCE: (u64, u64) = (12, 1);

/// The transport endpoint of both phases.
pub const PATH: &str = "/_cluster_internal/search_dfs";

/// What a node does with its shards.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub enum Phase {
    /// Searches them, on its own.
    #[default]
    Alone,
    /// Counts what the search scores with.
    Count,
    /// Searches them and scores with what all nodes counted.
    Score(Arc<Statistics>),
}

/// A phase of a search on a node's shards, and the restricted user it runs as.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Phased {
    pub search: ShardSearch,
    pub identity: Option<Identity>,
    pub phase: Phase,
}

/// The phase in which the nodes of `plan` search for `request`: with the sums of what they count, once they have. A
/// node that does not answer counts nothing; the search itself then finds another copy of its shards.
pub(super) async fn count(
    (cluster, engine, reader): (&Arc<Cluster>, &Arc<Engine>, &Reader),
    plan: &Plan,
    request: &ShardSearch,
) -> Phase {
    let nodes = plan.first();
    if !request.dfs || nodes.len() < 2 || !cluster.state().all_have(SINCE) {
        return Phase::Alone;
    }
    let identity = Identity::restricted(reader);
    let asks = nodes.into_iter().map(|(member, shards)| {
        let request = ShardSearch {
            shards,
            ..request.clone()
        };
        let user = (reader, identity.clone());
        ask_node(cluster, engine, member, (request, Phase::Count), user)
    });
    let mut sums = Statistics::default();
    for answer in join_all(asks).await {
        if let Ok((ShardAnswer::Counted(counts), _)) = answer {
            sums.add(counts);
        }
    }
    Phase::Score(Arc::new(sums))
}

/// The transport endpoint: a phase of a search on this node's shards.
pub async fn endpoint(State(context): State<Arc<Context>>, body: Bytes) -> Response {
    let Ok(asked) = postcard::from_bytes::<Phased>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let reader = match asked.identity {
        Some(identity) => match secured::reader(&context, identity) {
            Ok(reader) => reader,
            Err(refused) => return refused.into_response(),
        },
        None => Reader::default(),
    };
    let engine = Arc::clone(&context.engine);
    let indices = asked.search.index.clone();
    let search = move || run_shards(&engine, &asked.search, &asked.phase, &reader);
    super::respond(&indices, search).await
}
