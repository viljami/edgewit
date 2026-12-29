//! What each node says of itself for `_cluster/stats` and `_cat/allocation`: its machine, its process and the shard
//! copies it holds.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use axum::{
    Json,
    extract::State,
    response::{IntoResponse, Response},
};
use edgewit_cluster::{
    Member,
    state::{Kind, ShardState},
};
use edgewit_core::{catalog::IndexMeta, engine::Engine, error::IndexError, index_stats};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Cluster, route::Context, shards::Figures};
use crate::{indices::blocking, info, node::Node, nodes_stats};

/// The transport path a node answers with its report.
pub const PATH: &str = "/_cluster_internal/report";

/// How long a node may take to answer.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The parts of `_nodes/stats` in a report.
const STATS: &[&str] = &["indices", "os", "process", "fs", "breaker"];

/// What a node says of itself.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Report {
    /// The OpenSearch version it answers as.
    pub version: String,
    /// The operating system, such as `Debian GNU/Linux 12 (bookworm)`.
    pub system: Option<String>,
    pub processors: u64,
    /// Its `indices`, `os`, `process`, `fs` and `breakers` of `_nodes/stats`.
    pub stats: Value,
    pub copies: Vec<Copy>,
    /// Its process, the build of Edgewit, and when it started, in milliseconds since the epoch.
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub build: Option<String>,
    #[serde(default)]
    pub started: Option<u64>,
}

/// A shard copy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copy {
    pub uuid: String,
    pub shard: u32,
    #[serde(flatten)]
    pub figures: Figures,
    pub segments: u64,
}

/// The nodes asked, each with its report when it gave one.
pub type Reports = Vec<(Member, Option<Report>)>;

/// This node's report.
///
/// # Errors
///
/// A copy cannot be opened.
pub fn local(engine: &Engine, node: &Node) -> Result<Report, IndexError> {
    let copies = engine
        .local_copies()?
        .into_iter()
        .map(|(meta, shard)| Copy {
            uuid: meta.uuid,
            shard: shard.number(),
            figures: Figures::of(&shard),
            segments: shard.searcher().segment_readers().len() as u64,
        });
    Ok(Report {
        version: info::OPENSEARCH_VERSION.to_owned(),
        system: nodes_stats::system::release(),
        processors: std::thread::available_parallelism().map_or(1, |n| n.get() as u64),
        copies: copies.collect(),
        stats: nodes_stats::stats(node, engine, STATS, (index_stats::SUPPORTED, ""))?,
        pid: Some(std::process::id()),
        build: Some(info::BUILD_HASH.to_owned()),
        started: Some(node.started),
    })
}

/// This node as a member: of its cluster, or of one of its own.
#[must_use]
pub fn myself(node: &Node) -> Member {
    let address = node.publish_address().to_string();
    Member {
        id: node.id.clone(),
        name: node.name.clone(),
        transport: address.clone(),
        http: address,
        roles: node.sorted_roles(),
        attributes: node.attributes.clone(),
        ..Member::default()
    }
}

/// The reports of the nodes that `list` (ids, names and patterns) selects, every one without it.
pub async fn gather(
    engine: &Arc<Engine>,
    node: &Arc<Node>,
    cluster: Option<&Cluster>,
    list: Option<&str>,
) -> Reports {
    let own = || {
        let (engine, node) = (Arc::clone(engine), Arc::clone(node));
        async move { blocking(move || local(&engine, &node)).await.ok() }
    };
    let Some(cluster) = cluster else {
        return match list {
            Some(list) if !crate::nodes::selects(node, list) => Vec::new(),
            _ => vec![(myself(node), own().await)],
        };
    };
    let manager = cluster.manager().map(|member| member.id);
    let state = cluster.state();
    let selected = state.live_members().filter(|member| {
        let is_manager = manager.as_ref() == Some(&member.id);
        list.is_none_or(|list| {
            crate::nodes::selects_member(member, is_manager, &cluster.local.id, list)
        })
    });
    let asked = selected.map(|member| async {
        if member.id == cluster.local.id {
            return (member.clone(), own().await);
        }
        let report = cluster
            .client
            .post_json::<_, Report>(&member.transport, PATH, &(), TIMEOUT);
        let report = cluster.unless_gone(&member.id, report).await;
        if let Err(err) = &report {
            tracing::debug!("node [{}] gave no report: {err}", member.name);
        }
        (member.clone(), report.ok())
    });
    futures_util::future::join_all(asked).await
}

/// The transport endpoint: this node's report.
pub async fn endpoint(State(context): State<Arc<Context>>) -> Response {
    let (engine, node) = (Arc::clone(&context.engine), Arc::clone(&context.node));
    match blocking(move || local(&engine, &node)).await {
        Ok(report) => Json(report).into_response(),
        Err(err) => err.into_response(),
    }
}

/// The copies reported, by index uuid, shard number and node id.
#[must_use]
pub fn by_place(reports: &Reports) -> BTreeMap<(&str, u32, &str), &Copy> {
    reports
        .iter()
        .flat_map(|(member, report)| {
            let copies = report.iter().flat_map(|report| &report.copies);
            copies.map(|copy| ((copy.uuid.as_str(), copy.shard, member.id.as_str()), copy))
        })
        .collect()
}

/// Where a shard copy is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub uuid: String,
    pub shard: u32,
    pub node: String,
    pub primary: bool,
    /// Whether it serves, instead of being copied.
    pub started: bool,
}

/// Every copy of the shards of `metas` that is on a live node.
#[must_use]
pub fn placed(node: &Node, cluster: Option<&Cluster>, metas: &[IndexMeta]) -> Vec<Placed> {
    let state = cluster.map(Cluster::state);
    let mut placed = Vec::new();
    for meta in metas {
        for shard in 0..meta.settings.number_of_shards {
            let mut add = |node: &str, primary, started| {
                placed.push(Placed {
                    uuid: meta.uuid.clone(),
                    shard,
                    node: node.to_owned(),
                    primary,
                    started,
                });
            };
            let Some(state) = &state else {
                add(&node.id, true, true);
                continue;
            };
            for copy in state.listed(&meta.uuid, shard) {
                let primary = copy.kind == Kind::Primary;
                match copy.state {
                    ShardState::Started(member) => add(&member.id, primary, true),
                    ShardState::Initializing(member) => add(&member.id, primary, false),
                    ShardState::Unassigned => {}
                }
            }
        }
    }
    placed
}
