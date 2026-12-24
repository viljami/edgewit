//! `GET /_shard_stores` and `GET /{index}/_shard_stores`: the nodes that hold a copy of each shard, by default of those
//! that lack one.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/shard-stores/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_cluster::state::Kind;
use edgewit_core::{engine::Engine, settings::Level};
use serde_json::{Map, Value, json};

use crate::{
    cluster::Cluster,
    cluster_state::copies::{self, Copy, nodes},
    error::OpenSearchError,
    index_options::{Closed, available_or_none},
    indices::blocking,
    node::Node,
    params, render,
};

type Params = Query<Vec<(String, String)>>;

/// The parameters besides the global ones.
const ALLOWED: &[&str] = &[
    "allow_no_indices",
    "expand_wildcards",
    "ignore_unavailable",
    "status",
];

/// The health of a shard, as `status` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Health {
    Green,
    Yellow,
    Red,
}

impl Health {
    /// That of a shard with these `copies`: red without its primary, yellow without another copy.
    fn of(copies: &[Copy]) -> Self {
        let started = |copy: &Copy| copy.node.is_some() && !copy.initializing;
        let primary = |copy: &&Copy| copy.kind == Kind::Primary;
        if !copies.iter().find(primary).is_none_or(started) {
            Self::Red
        } else if copies.iter().all(started) {
            Self::Green
        } else {
            Self::Yellow
        }
    }

    /// Those that `status` asks for, yellow and red without one.
    fn asked(query: &[(String, String)]) -> Result<Vec<Self>, OpenSearchError> {
        let mut asked = Vec::new();
        for name in params::last(query, "status")
            .unwrap_or("yellow,red")
            .split(',')
        {
            match name.to_lowercase().as_str() {
                "all" => return Ok(vec![Self::Green, Self::Yellow, Self::Red]),
                "green" => asked.push(Self::Green),
                "yellow" => asked.push(Self::Yellow),
                "red" => asked.push(Self::Red),
                _ => {
                    return Err(OpenSearchError::illegal_argument(format!(
                        "unknown cluster health status [{name}]"
                    )));
                }
            }
        }
        Ok(asked)
    }
}

/// Handles `GET /_shard_stores`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or an invalid value.
#[utoipa::path(
    get,
    path = "/_shard_stores",
    responses((status = 200, description = "The nodes with a copy of each shard.", content_type = "application/json"))
)]
pub async fn all(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    answer(engine, &node, cluster, "_all", (&uri, &query)).await
}

/// Handles `GET /{index}/_shard_stores`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or an invalid value, a 404 for a missing index.
#[utoipa::path(
    get,
    path = "/{index}/_shard_stores",
    params(("index" = String, Path, description = "An index expression.")),
    responses((status = 200, description = "The nodes with a copy of each shard.", content_type = "application/json"))
)]
pub async fn some(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    answer(engine, &node, cluster, &index, (&uri, &query)).await
}

async fn answer(
    engine: Arc<Engine>,
    node: &Node,
    cluster: Option<Arc<Cluster>>,
    expr: &str,
    (uri, query): (&Uri, &[(String, String)]),
) -> Result<Response, Response> {
    params::check(uri, query, ALLOWED)?;
    let pretty = render::is_pretty(query)?;
    let asked = Health::asked(query)?;
    let expr = available_or_none(engine.catalog(), query, expr, Closed::Kept)?;
    let metas = blocking(move || {
        let catalog = engine.catalog();
        let names = catalog.resolve_for(&expr, Level::MetadataRead)?;
        Ok(names
            .iter()
            .filter_map(|name| catalog.get(name))
            .collect::<Vec<_>>())
    })
    .await?;
    let state = cluster.map(|cluster| cluster.state());
    let nodes = nodes(node, state.as_deref());
    let mut indices = Map::new();
    for meta in &metas {
        let copies = copies::of(meta, &node.id, state.as_deref());
        let shards: Map<String, Value> = copies
            .chunk_by(|a, b| a.shard == b.shard)
            .filter(|copies| asked.contains(&Health::of(copies)))
            .map(|copies| {
                let stores: Vec<Value> = copies
                    .iter()
                    .filter_map(|copy| store(copy, &nodes))
                    .collect();
                (copies[0].shard.to_string(), json!({ "stores": stores }))
            })
            .collect();
        if !shards.is_empty() {
            indices.insert(meta.name.clone(), json!({ "shards": shards }));
        }
    }
    Ok(render::json(&json!({ "indices": indices }), pretty))
}

/// `copy` as a store on its node; `None` while it is on none.
fn store(copy: &Copy, nodes: &Value) -> Option<Value> {
    let id = copy.node.as_ref()?;
    Some(json!({
        id: nodes.get(id)?,
        "allocation_id": copy.allocation_id(id),
        "allocation": if copy.kind == Kind::Primary { "primary" } else { "replica" },
    }))
}

#[cfg(test)]
mod tests;
