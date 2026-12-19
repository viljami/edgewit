//! `GET /_cluster/health`: OpenSearch's cluster health API for one node (ADR 0019). Every primary shard is on this
//! node; a replica can never be assigned, since a node does not hold a copy of its own shards. So the cluster is red
//! while recovery replays the shards, yellow when an index asks for replicas, and green otherwise, as a one-node
//! OpenSearch reports it.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-health/>

use std::{sync::Arc, time::Duration};

use axum::{
    extract::{Query, State},
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_cluster::{ClusterState, state::ShardState};
use edgewit_core::{catalog::IndexMeta, engine::Engine};
use serde_json::{Value, json};

use crate::{
    cluster::Cluster, error::OpenSearchError, indices::blocking, node::Node, params, render,
};

/// The parameters this route accepts besides the global ones.
const ALLOWED: &[&str] = &[
    "wait_for_status",
    "timeout",
    "local",
    "level",
    "cluster_manager_timeout",
    "wait_for_nodes",
    "wait_for_active_shards",
    "wait_for_no_relocating_shards",
    "wait_for_no_initializing_shards",
    "wait_for_events",
];

/// How long `wait_for_status` waits by default: OpenSearch's `timeout` default.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// How often a waiting request looks again.
const POLL: Duration = Duration::from_millis(100);

/// An index's health on one node: yellow when it asks for replicas, which one node cannot assign.
#[must_use]
pub fn index_status(meta: &IndexMeta) -> &'static str {
    if meta.settings.number_of_replicas > 0 {
        "yellow"
    } else {
        "green"
    }
}

/// The cluster's shard counts and status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Health {
    pub status: Status,
    pub nodes: u64,
    pub data_nodes: u64,
    pub primaries: u64,
    pub active: u64,
    pub initializing: u64,
    /// Copies moving to another node to balance the nodes (ADR 0024).
    pub relocating: u64,
    pub unassigned: u64,
}

/// A health status, ordered from worst to best.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Red,
    Yellow,
    Green,
}

impl Status {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Yellow => "yellow",
            Self::Green => "green",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "red" => Some(Self::Red),
            "yellow" => Some(Self::Yellow),
            "green" => Some(Self::Green),
            _ => None,
        }
    }
}

impl Health {
    /// The health of every index the catalog holds. Before recovery ends the primaries are initializing.
    #[must_use]
    pub fn of(engine: &Engine) -> Self {
        let recovered = engine.is_recovered();
        let (mut primaries, mut unassigned) = (0, 0);
        for meta in engine.catalog().list() {
            let shards = u64::from(meta.settings.number_of_shards);
            primaries += shards;
            unassigned += shards * u64::from(meta.settings.number_of_replicas);
        }
        let status = if !recovered && primaries > 0 {
            Status::Red
        } else if unassigned > 0 {
            Status::Yellow
        } else {
            Status::Green
        };
        Self {
            status,
            nodes: 1,
            data_nodes: 1,
            primaries: if recovered { primaries } else { 0 },
            active: if recovered { primaries } else { 0 },
            initializing: if recovered { 0 } else { primaries },
            relocating: 0,
            unassigned,
        }
    }

    /// The health of a cluster by OpenSearch's rules: red while a primary is unassigned (its node is gone), yellow
    /// while a replica is unassigned or still being copied, green otherwise.
    #[must_use]
    pub fn of_cluster(state: &ClusterState) -> Self {
        let (mut primaries, mut missing, mut active, mut initializing, mut unassigned) =
            (0, 0, 0, 0, 0);
        let mut relocating = 0;
        for (uuid, index) in &state.metadata.indices {
            for number in 0..index.shards {
                if matches!(state.shard(uuid, number), ShardState::Started(_)) {
                    primaries += 1;
                } else {
                    missing += 1;
                }
                // The new copy of a moving shard is counted as relocating, not as a replica.
                let target = state
                    .copies(uuid, number)
                    .and_then(|copies| copies.moving.as_ref())
                    .map(|moving| moving.to.as_str());
                relocating += u64::from(target.is_some());
                let mut replicas = state.replicas(uuid, number);
                replicas.retain(|replica| {
                    !matches!(replica, ShardState::Initializing(member) if Some(member.id.as_str()) == target)
                });
                for replica in &replicas {
                    match replica {
                        ShardState::Started(_) => active += 1,
                        ShardState::Initializing(_) => initializing += 1,
                        ShardState::Unassigned => unassigned += 1,
                    }
                }
                unassigned += u64::from(index.replicas).saturating_sub(replicas.len() as u64);
            }
        }
        let status = if missing > 0 {
            Status::Red
        } else if initializing + unassigned > 0 {
            Status::Yellow
        } else {
            Status::Green
        };
        let live: Vec<_> = state.live_members().collect();
        Self {
            status,
            nodes: live.len() as u64,
            data_nodes: live.iter().filter(|member| member.is_data()).count() as u64,
            primaries,
            active: primaries + active,
            initializing,
            relocating,
            unassigned: missing + unassigned,
        }
    }

    /// The health this node reports: the cluster's in a cluster, else its own.
    ///
    /// # Errors
    ///
    /// The blocking task fails.
    pub async fn current(engine: Arc<Engine>, cluster: Option<&Cluster>) -> Result<Self, Response> {
        match cluster {
            Some(cluster) => Ok(Self::of_cluster(&cluster.state())),
            None => blocking(move || Ok(Self::of(&engine)))
                .await
                .map_err(IntoResponse::into_response),
        }
    }

    /// The share of shard copies that are active, in percent, computed in OpenSearch's order; 100 when there are none.
    #[must_use]
    pub fn active_percent(&self) -> f64 {
        let total = self.active + self.initializing + self.unassigned;
        if total == 0 {
            100.0
        } else {
            let float = |count: u64| f64::from(u32::try_from(count).unwrap_or(u32::MAX));
            float(self.active) / float(total) * 100.0
        }
    }
}

/// Handles `GET /_cluster/health`. With `wait_for_status`, waits up to `timeout` (30 s by default) for the status
/// and answers 408 with `timed_out` when it is not reached, as OpenSearch does; `wait_for_no_relocating_shards`
/// waits the same way until no copy is moving (ADR 0024). The other `wait_for_*` parameters are met at once.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or an invalid value.
#[utoipa::path(
    get,
    path = "/_cluster/health",
    responses((status = 200, description = "Cluster health.", content_type = "application/json"))
)]
pub async fn health(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, ALLOWED)?;
    let pretty = render::is_pretty(&query)?;
    let wanted = validate(&query)?;
    let settled = params::boolean(&query, "wait_for_no_relocating_shards")?.unwrap_or(false);
    let timeout = params::last(&query, "timeout")
        .and_then(params::duration)
        .unwrap_or(DEFAULT_TIMEOUT);
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let health = Health::current(Arc::clone(&engine), cluster.as_deref()).await?;
        let reached = wanted.is_none_or(|wanted| health.status >= wanted)
            && (!settled || health.relocating == 0);
        if reached || tokio::time::Instant::now() >= deadline {
            let mut response = render::json(&body(&node, &health, !reached), pretty);
            if !reached {
                *response.status_mut() = StatusCode::REQUEST_TIMEOUT;
            }
            return Ok(response);
        }
        tokio::time::sleep(POLL).await;
    }
}

/// The health body.
fn body(node: &Node, health: &Health, timed_out: bool) -> Value {
    json!({
        "cluster_name": node.cluster_name,
        "status": health.status.as_str(),
        "timed_out": timed_out,
        "number_of_nodes": health.nodes,
        "number_of_data_nodes": health.data_nodes,
        "discovered_cluster_manager": true,
        "discovered_master": true,
        "active_primary_shards": health.primaries,
        "active_shards": health.active,
        "relocating_shards": health.relocating,
        "initializing_shards": health.initializing,
        "unassigned_shards": health.unassigned,
        "delayed_unassigned_shards": 0,
        "number_of_pending_tasks": 0,
        "number_of_in_flight_fetch": 0,
        "task_max_waiting_in_queue_millis": 0,
        "active_shards_percent_as_number": health.active_percent(),
    })
}

/// Checks the values of the accepted parameters, with OpenSearch's wording. Returns the status to wait for.
fn validate(query: &[(String, String)]) -> Result<Option<Status>, OpenSearchError> {
    let wanted = match params::last(query, "wait_for_status") {
        None => None,
        Some(text) => Some(Status::parse(text).ok_or_else(|| {
            // OpenSearch reports Java's failed enum lookup of the value in upper case.
            OpenSearchError::illegal_argument(format!(
                "No enum constant org.opensearch.cluster.health.ClusterHealthStatus.{}",
                text.to_uppercase()
            ))
        })?),
    };
    params::time_value(query, "timeout")?;
    params::time_value(query, "cluster_manager_timeout")?;
    params::boolean(query, "local")?;
    if let Some(level) = params::last(query, "level").filter(|level| *level != "cluster") {
        return Err(OpenSearchError::illegal_argument(format!(
            "level [{level}] is not supported, only [cluster]"
        )));
    }
    Ok(wanted)
}

#[cfg(test)]
mod tests;
