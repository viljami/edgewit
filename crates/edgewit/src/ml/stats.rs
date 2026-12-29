//! What the nodes count of their models (ADR 0371): `_plugins/_ml/stats`. Each node answers for itself, and in a cluster
//! the one that was asked puts the answers together ([`crate::cluster::stats`]).

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_ml::{
    model::State as ModelState,
    registry::Registry,
    stats::{Asked, Now},
};
use serde_json::{Map, Value, json};

use super::{Ml, Params, checked, parse, store};
use crate::{error::OpenSearchError, node::Node, nodes, render, state::AppState};

/// Whether `node` is one of `list`; an empty one means all.
pub(super) fn is_asked(node: &Node, list: &[String]) -> bool {
    list.is_empty() || nodes::selects(node, &list.join(","))
}

/// The numbers of the cluster, by what `registry` has. OpenSearch says how the index of each kind is doing, which it
/// makes with the first document; here nothing can be wrong with one.
fn of_cluster(registry: &Registry) -> Map<String, Value> {
    let (models, connectors) = (
        registry.models.entries.len(),
        registry.connectors.entries.len(),
    );
    let status = |count: usize| json!(if count > 0 { "green" } else { "non-existent" });
    [
        ("ml_model_index_status", status(models)),
        ("ml_connector_index_status", status(connectors)),
        ("ml_config_index_status", status(connectors)),
        ("ml_task_index_status", status(registry.tasks.entries.len())),
        (
            "ml_controller_index_status",
            status(registry.controllers.entries.len()),
        ),
        ("ml_model_count", json!(models)),
        ("ml_connector_count", json!(connectors)),
    ]
    .map(|(name, number)| (name.to_owned(), number))
    .into_iter()
    .collect()
}

impl Ml {
    /// The models of `registry` that this node can call at once, with the bytes of those that are in its memory.
    pub(super) fn here<'a>(
        &self,
        registry: &'a Registry,
    ) -> Vec<(&'a str, &'a edgewit_ml::model::Model, Option<usize>)> {
        let loaded = self.local.sizes();
        let models = registry.models.iter().filter_map(|(id, model)| {
            let bytes = loaded.get(id).copied();
            let is_here = match model.model_state {
                _ if model.algorithm() != "REMOTE" => bytes.is_some(),
                ModelState::Deployed => true,
                // A call deploys it, which only its server has to know.
                ModelState::Registered => !self.counts.times(id).is_empty(),
                ModelState::Registering
                | ModelState::Undeployed
                | ModelState::DeployFailed
                | ModelState::Trained => false,
            };
            is_here.then_some((id.as_str(), model, bytes))
        });
        models.collect()
    }
}

async fn answer(
    state: &AppState,
    (nodes, names): (Option<String>, Option<&str>),
    (uri, query): (&Uri, &Params),
    body: &[u8],
) -> Result<Response, Response> {
    let pretty = checked(uri, query, &[])?;
    // A body says everything, also which nodes are asked.
    let asked = if body.is_empty() {
        Asked::named(names).map(|mut asked| {
            asked.nodes.extend(nodes);
            asked
        })
    } else {
        Asked::read(&parse(body, "")?)
    };
    let asked = asked.map_err(OpenSearchError::from)?;
    let registry = store::read(state).await?;
    let mut shown = asked.of_cluster(of_cluster(&registry));
    let node = &state.node;
    if asked.asks_nodes() && is_asked(node, &asked.nodes) {
        let ml = &node.ml;
        ml.counts.keep(|id| registry.models.get(id).is_some());
        let now = Now {
            tasks: ml.local.running().len(),
            models: ml.here(&registry).len(),
        };
        if let Some(own) = ml.counts.show(&asked, now) {
            shown.insert("nodes".to_owned(), json!({&node.id: own}));
        }
    }
    Ok(render::json(&Value::Object(shown), pretty))
}

/// Handles `GET /_plugins/_ml/stats`: how many models and connectors there are, and how often each node called, deployed
/// and undeployed models. A body can ask for some of that.
///
/// # Errors
///
/// 400 for a body that asks for something that there is not.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/stats",
    responses(
        (status = 200, description = "The numbers of the cluster and of each node."),
        (status = 400, description = "The body asks for something that there is not.")
    )
)]
pub async fn all(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&state, (None, None), (&uri, &query), &body).await
}

/// Handles `GET /_plugins/_ml/stats/{stat}`: some of the numbers.
///
/// # Errors
///
/// 400 for a number that there is not.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/stats/{stat}",
    params(("stat" = String, Path, description = "The numbers, with commas between them.")),
    responses(
        (status = 200, description = "Those numbers."),
        (status = 400, description = "No such number.")
    )
)]
pub async fn some(
    State(state): State<AppState>,
    Path(names): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&state, (None, Some(&names)), (&uri, &query), &body).await
}

/// Handles `GET /_plugins/_ml/{node_id}/stats`: the numbers of the cluster and of some nodes.
///
/// # Errors
///
/// 400 for a body that asks for something that there is not.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/{node_id}/stats",
    params(("node_id" = String, Path, description = "The nodes, with commas between them.")),
    responses(
        (status = 200, description = "The numbers of the cluster and of those nodes."),
        (status = 400, description = "The body asks for something that there is not.")
    )
)]
pub async fn of_nodes(
    State(state): State<AppState>,
    Path(nodes): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&state, (Some(nodes), None), (&uri, &query), &body).await
}

/// Handles `GET /_plugins/_ml/{node_id}/stats/{stat}`: some of the numbers of some nodes.
///
/// # Errors
///
/// 400 for a number that there is not.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/{node_id}/stats/{stat}",
    params(
        ("node_id" = String, Path, description = "The nodes, with commas between them."),
        ("stat" = String, Path, description = "The numbers, with commas between them.")
    ),
    responses(
        (status = 200, description = "Those numbers."),
        (status = 400, description = "No such number.")
    )
)]
pub async fn some_of_nodes(
    State(state): State<AppState>,
    Path((nodes, names)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&state, (Some(nodes), Some(&names)), (&uri, &query), &body).await
}
