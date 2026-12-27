//! `GET /_plugins/_neural[/{node_id}]/stats[/{stat}]`: how often processors and queries of neural search ran on each node,
//! and how many pipelines have them (ADR 0372). Nothing is counted until `plugins.neural_search.stats_enabled` is on.
//! <https://docs.opensearch.org/3.10/vector-search/api/neural/>

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use axum::{
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_core::engine::Engine;
use edgewit_neural_stats::{
    answer::{self, Asked, OPTIONS},
    counts::Counts,
    usage::{self, Usage},
};
use serde_json::{Map, Value, json};

use crate::{
    cluster_settings::Store, error::OpenSearchError, info::OPENSEARCH_VERSION, node::Node, params,
    render, security::audit, state::AppState,
};

/// The setting that turns the counts on. Those from before it was off are gone.
pub const ENABLED: &str = "plugins.neural_search.stats_enabled";

/// The parameters with which a node tells the one that was asked all it knows.
pub(crate) const RAW: &str = "flat_stat_paths=true&include_metadata=true&include_all_nodes=false&include_individual_nodes=true";

/// How long the ids of nodes are: those of Edgewit, and those of OpenSearch, which passes over all others.
const IDS: [usize; 2] = [20, 22];

type Parameters = Query<Vec<(String, String)>>;

/// Counts what runs on a node.
#[derive(Debug, Clone)]
pub struct Counter {
    counts: Arc<Counts>,
    settings: Arc<Store>,
}

impl Counter {
    #[must_use]
    pub fn of(node: &Node) -> Self {
        Self {
            counts: Arc::clone(&node.neural),
            settings: Arc::clone(&node.settings),
        }
    }

    /// Whether anything is counted. What was counted before is gone if not.
    fn is_on(&self) -> bool {
        let is_on = self.settings.is_on(ENABLED);
        if !is_on {
            self.counts.clear();
        }
        is_on
    }

    /// Counts each of `used`.
    pub(crate) fn add(&self, used: &[Usage]) {
        if !used.is_empty() && self.is_on() {
            self.counts.add(used, audit::now_millis());
        }
    }
}

/// Handles `GET /_plugins/_neural/stats`.
///
/// # Errors
///
/// A 403 while the setting is off, and a 400 for a parameter that is not one or has a wrong value.
#[utoipa::path(
    get,
    path = "/_plugins/_neural/stats",
    responses(
        (status = 200, description = "What every node counted, their sums, and how many processors pipelines have."),
        (status = 403, description = "`plugins.neural_search.stats_enabled` is off.")
    )
)]
pub async fn all(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    shown(&state, (None, ""), &uri, &query)
}

/// Handles `GET /_plugins/_neural/stats/{stat}`.
///
/// # Errors
///
/// As [`all`], and a 400 for an unknown name.
#[utoipa::path(
    get,
    path = "/_plugins/_neural/stats/{stat}",
    params(("stat" = String, Path, description = "Names of statistics, without their paths.")),
    responses(
        (status = 200, description = "The statistics named, of every node."),
        (status = 400, description = "No such statistic."),
        (status = 403, description = "`plugins.neural_search.stats_enabled` is off.")
    )
)]
pub async fn stat(
    State(state): State<AppState>,
    Path(names): Path<String>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    shown(&state, (None, &names), &uri, &query)
}

/// Handles `GET /_plugins/_neural/{node_id}/stats`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_plugins/_neural/{node_id}/stats",
    params(("node_id" = String, Path, description = "Node ids. Anything else means every node.")),
    responses(
        (status = 200, description = "What those nodes counted."),
        (status = 403, description = "`plugins.neural_search.stats_enabled` is off.")
    )
)]
pub async fn of_nodes(
    State(state): State<AppState>,
    Path(nodes): Path<String>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    shown(&state, (Some(&nodes), ""), &uri, &query)
}

/// Handles `GET /_plugins/_neural/{node_id}/stats/{stat}`.
///
/// # Errors
///
/// As [`stat`].
#[utoipa::path(
    get,
    path = "/_plugins/_neural/{node_id}/stats/{stat}",
    params(
        ("node_id" = String, Path, description = "Node ids. Anything else means every node."),
        ("stat" = String, Path, description = "Names of statistics, without their paths."),
    ),
    responses(
        (status = 200, description = "The statistics named, of those nodes."),
        (status = 400, description = "No such statistic."),
        (status = 403, description = "`plugins.neural_search.stats_enabled` is off.")
    )
)]
pub async fn of_nodes_stat(
    State(state): State<AppState>,
    Path((nodes, names)): Path<(String, String)>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    shown(&state, (Some(&nodes), &names), &uri, &query)
}

fn shown(
    state: &AppState,
    (nodes, names): (Option<&str>, &str),
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    let node = &state.node;
    if !Counter::of(node).is_on() {
        return Ok((StatusCode::FORBIDDEN, "Stats endpoint is disabled").into_response());
    }
    let asked = asked(uri, query, names)?;
    let pretty = render::is_pretty(query)?;
    let is_asked = nodes
        .and_then(ids)
        .is_none_or(|ids| ids.split(',').any(|id| id == node.id));
    let told = || (node.id.clone(), node.neural.told(audit::now_millis()));
    let told: BTreeMap<_, _> = is_asked.then(told).into_iter().collect();
    let info = info(node, &state.engine).map_err(OpenSearchError::from)?;
    let about = json!({
        "_nodes": {"total": told.len(), "successful": told.len(), "failed": 0},
        "cluster_name": node.cluster_name,
    });
    Ok(render::json(
        &whole(about, asked.answer(info, told)),
        pretty,
    ))
}

/// What `query` asks for of the statistics `names`.
fn asked(uri: &Uri, query: &[(String, String)], names: &str) -> Result<Asked, OpenSearchError> {
    let mut on = BTreeSet::new();
    for (name, default) in OPTIONS {
        if params::boolean(query, name)?.unwrap_or(default) {
            on.insert(name);
        }
    }
    let asked = Asked::new(names, on).map_err(|unknown| {
        let unknown: Vec<String> = unknown.iter().map(|name| format!("[{name}]")).collect();
        let plural = if unknown.len() == 1 { "" } else { "s" };
        OpenSearchError::illegal_argument(format!(
            "request [{}] contains unrecognized stat{plural}: {}",
            uri.path(),
            unknown.join(", ")
        ))
    })?;
    super::timeout(query, "NeuralStatsRequest")?;
    let mut known: Vec<&str> = OPTIONS.iter().map(|(name, _)| *name).collect();
    known.push("timeout");
    params::check(uri, query, &known)?;
    Ok(asked)
}

/// The ids in the comma list `nodes`; `None` when nothing in it can be one, which asks every node.
pub(crate) fn ids(nodes: &str) -> Option<String> {
    let is_known = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let ids = nodes
        .split(',')
        .filter(|id| IDS.contains(&id.len()) && id.chars().all(is_known));
    let ids: Vec<&str> = ids.collect();
    (!ids.is_empty()).then(|| ids.join(","))
}

/// How many processors the stored pipelines have.
fn info(
    node: &Node,
    engine: &Engine,
) -> Result<Map<String, Value>, edgewit_core::error::IndexError> {
    let ingest = node.pipelines.get(None)?;
    let mut counts = usage::configured(
        ingest.iter().map(|(_, pipeline)| pipeline),
        &["processors"],
        usage::ingest,
    );
    let search = engine.search_pipelines().get(None)?;
    let lists = [
        "request_processors",
        "phase_results_processors",
        "response_processors",
    ];
    counts.extend(usage::configured(search.values(), &lists, usage::search));
    Ok(answer::info(OPENSEARCH_VERSION, &counts))
}

fn whole(mut about: Value, answer: Map<String, Value>) -> Value {
    if let Value::Object(about) = &mut about {
        about.extend(answer);
    }
    about
}

/// The answer to the request `uri` for the statistics `names` out of `told`, what all nodes said with [`RAW`].
///
/// # Errors
///
/// As [`all`].
pub(crate) fn joined(uri: &Uri, names: &str, mut told: Value) -> Result<Value, OpenSearchError> {
    let asked = asked(uri, &params::pairs(uri), names)?;
    let mut part = |name: &str| match told[name].take() {
        Value::Object(part) => part,
        _ => Map::new(),
    };
    let nodes = part("nodes")
        .into_iter()
        .filter_map(|(id, told)| match told {
            Value::Object(told) => Some((id, told)),
            _ => None,
        });
    let nodes = nodes.collect();
    let answer = asked.answer(part("info"), nodes);
    if let Value::Object(told) = &mut told {
        told.retain(|name, _| name == "_nodes" || name == "cluster_name");
    }
    Ok(whole(told, answer))
}

#[cfg(test)]
mod tests;
