//! What the nodes of a cluster ask each other about their top searches.

use std::{sync::Arc, time::Duration};

use axum::{Json, extract::State};
use futures_util::future::join_all;

use super::record::{Metric, Record};
use crate::{
    cluster::route::Context,
    nodes::{selects, selects_member},
    state::AppState,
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

/// The top searches by `metric` of the nodes that `nodes` selects, or of all. A node that does not answer has none.
pub(super) async fn gather(
    state: &AppState,
    nodes: Option<&str>,
    metric: Metric,
) -> Vec<Arc<Record>> {
    let node = &state.node;
    let here = || node.insights.top(&node.settings, metric);
    let Some(cluster) = &state.cluster else {
        let is_asked = nodes.is_none_or(|list| selects(node, list));
        return if is_asked { here() } else { Vec::new() };
    };
    let manager = cluster.manager().map(|member| member.id);
    let now = cluster.state();
    let members = now.live_members().filter(|member| {
        let is_manager = manager.as_ref() == Some(&member.id);
        nodes.is_none_or(|list| selects_member(member, is_manager, &cluster.local.id, list))
    });
    let asked = members.map(async |member| {
        if member.id == cluster.local.id {
            return here();
        }
        let sent = cluster
            .client
            .post_json(&member.transport, PATH, &metric, TIMEOUT);
        let sent = cluster.unless_gone(&member.id, sent).await;
        sent.unwrap_or_default()
    });
    join_all(asked).await.into_iter().flatten().collect()
}
