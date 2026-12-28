//! What the nodes of a cluster ask each other about their top searches.

use std::{sync::Arc, time::Duration};

use axum::{Json, extract::State};
use futures_util::future::join_all;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::record::{Metric, Record};
use crate::{
    cluster::route::Context,
    node::Node,
    nodes::{selects, selects_member},
    state::AppState,
    tasks::search::{Listed, listed},
};

/// The transport endpoint.
pub(crate) const PATH: &str = "/_cluster_internal/insights";

/// How long a node may take to answer.
const TIMEOUT: Duration = Duration::from_secs(5);

/// Answers another node.
pub(crate) async fn endpoint(
    State(context): State<Arc<Context>>,
    Json(metric): Json<Metric>,
) -> Json<Vec<Arc<Record>>> {
    let node = &context.node;
    Json(node.insights.top(&node.settings, metric))
}

/// Where a node is asked what runs on it.
pub(crate) const NOW: &str = "/_cluster_internal/insights/now";

/// What a node is asked about its searches of this moment.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub(crate) struct Look {
    /// With what they search for and what they used.
    pub is_whole: bool,
    /// The searches that ended lately, too.
    pub with_finished: bool,
}

/// What runs on a node, and what it keeps.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Seen {
    pub node: String,
    pub running: Vec<Listed>,
    pub finished: Vec<Arc<Record>>,
    /// How many searches of this window are kept, for each metric.
    pub sizes: [usize; Metric::ALL.len()],
    /// How many groups of similar searches there are. Older nodes have none.
    #[serde(default)]
    pub groups: [usize; Metric::ALL.len()],
}

fn seen(node: &Node, look: Look) -> Seen {
    let tasks = node.tasks.get();
    let insights = &node.insights;
    let sizes = insights.sizes(&node.settings);
    Seen {
        node: node.id.clone(),
        running: tasks.map_or_else(Vec::new, |tasks| listed(tasks, look.is_whole)),
        finished: if look.with_finished {
            insights.finished(&node.settings)
        } else {
            Vec::new()
        },
        sizes: sizes.map(|(size, _)| size),
        groups: sizes.map(|(_, groups)| groups),
    }
}

/// Answers another node what runs here.
pub(crate) async fn now(State(context): State<Arc<Context>>, Json(look): Json<Look>) -> Json<Seen> {
    Json(seen(&context.node, look))
}

/// What runs on the nodes that `nodes` selects, or on all. A node that does not answer is left out.
pub(super) async fn look(state: &AppState, nodes: Option<&str>, look: Look) -> Vec<Seen> {
    ask(state, nodes, (NOW, &look), || seen(&state.node, look)).await
}

/// The top searches by `metric` of the nodes that `nodes` selects, or of all. A node that does not answer has none.
pub(super) async fn gather(
    state: &AppState,
    nodes: Option<&str>,
    metric: Metric,
) -> Vec<Arc<Record>> {
    let node = &state.node;
    let here = || node.insights.top(&node.settings, metric);
    let found = ask(state, nodes, (PATH, &metric), here).await;
    found.into_iter().flatten().collect()
}

/// What the nodes that `nodes` selects, or all, say to a question at a path; `here` answers for this one.
async fn ask<T: DeserializeOwned>(
    state: &AppState,
    nodes: Option<&str>,
    (path, question): (&str, &(impl Serialize + Sync)),
    here: impl Fn() -> T,
) -> Vec<T> {
    let node = &state.node;
    let Some(cluster) = &state.cluster else {
        let is_asked = nodes.is_none_or(|list| selects(node, list));
        return if is_asked { vec![here()] } else { Vec::new() };
    };
    let manager = cluster.manager().map(|member| member.id);
    let now = cluster.state();
    let members = now.live_members().filter(|member| {
        let is_manager = manager.as_ref() == Some(&member.id);
        nodes.is_none_or(|list| selects_member(member, is_manager, &cluster.local.id, list))
    });
    let asked = members.map(async |member| {
        if member.id == cluster.local.id {
            return Some(here());
        }
        let sent = cluster
            .client
            .post_json(&member.transport, path, question, TIMEOUT);
        cluster.unless_gone(&member.id, sent).await.ok()
    });
    join_all(asked).await.into_iter().flatten().collect()
}
