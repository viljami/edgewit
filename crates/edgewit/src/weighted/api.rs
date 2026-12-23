//! `PUT`, `GET` and `DELETE /_cluster/routing/awareness/{attribute}/weights` (ADR 0211).
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-awareness/>

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_cluster::state::awareness::{Awareness, PREFIX};
use edgewit_core::error::{ErrorKind, IndexError};
use serde_json::{Map, Value, json};

use super::{SINCE, Weights, body, unsupported};
use crate::{cluster::Cluster, error::OpenSearchError, node::Node, params, render};

const PARAMS: &[&str] = &["timeout", "cluster_manager_timeout", "master_timeout"];
const GET_PARAMS: &[&str] = &["local", "cluster_manager_timeout", "master_timeout"];

type Params = Query<Vec<(String, String)>>;

/// The awareness the cluster settings set.
pub(crate) fn awareness(node: &Node) -> Awareness {
    let settings = node.settings.starting_with(PREFIX);
    let settings = settings.iter();
    Awareness::from_settings(settings.map(|(key, value)| (key.as_str(), value.as_str())))
}

/// OpenSearch's refusal of an attribute that is none of `awareness`.
fn check(awareness: &Awareness, attribute: &str) -> Result<(), IndexError> {
    if awareness.attributes.iter().any(|name| name == attribute) {
        return Ok(());
    }
    Err(IndexError::validation(&format!(
        "invalid awareness attribute {attribute} requested for weighted routing"
    )))
}

/// The attributes of the data nodes that are here.
pub(crate) fn attributes(node: &Node, cluster: Option<&Cluster>) -> Vec<BTreeMap<String, String>> {
    match cluster {
        Some(cluster) => {
            let state = cluster.state();
            let members = state.live_members().filter(|member| member.is_data());
            members.map(|member| member.attributes.clone()).collect()
        }
        None => vec![node.attributes.clone()],
    }
}

/// Refuses weights that leave out a value of `attribute`: one that is forced, or that a node has.
fn complete(
    weights: &BTreeMap<String, f64>,
    forced: &[String],
    nodes: &[BTreeMap<String, String>],
    attribute: &str,
) -> Result<(), IndexError> {
    let nodes = nodes.iter().filter_map(|node| node.get(attribute));
    let values: BTreeSet<&String> = forced.iter().chain(nodes).collect();
    match values.iter().find(|value| !weights.contains_key(**value)) {
        Some(value) => Err(unsupported(format!(
            "weight for [{value}] is not set and it is part of forced awareness value or a routing node has this attribute."
        ))),
        None => Ok(()),
    }
}

/// Handles `PUT /_cluster/routing/awareness/{attribute}/weights`: the share of the searches each value of `attribute`
/// gets.
///
/// # Errors
///
/// 400 for a body without weights and version, or an attribute that is not in
/// `cluster.routing.allocation.awareness.attributes`; 409 for a version that is not the current one, or a value without
/// a weight.
#[utoipa::path(
    put,
    path = "/_cluster/routing/awareness/{attribute}/weights",
    params(("attribute" = String, Path, description = "An awareness attribute, such as `zone`.")),
    responses(
        (status = 200, description = "The weights are set."),
        (status = 409, description = "The weights have another version, or a value has no weight."),
    )
)]
pub async fn put(
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(attribute): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, OpenSearchError> {
    params::check(&uri, &query, PARAMS)?;
    let pretty = params::boolean(&query, "pretty")?.unwrap_or(false);
    let (weights, version) = body::put(&attribute, &body)?;
    let awareness = awareness(&node);
    check(&awareness, &attribute)?;
    if let Some(cluster) = &cluster
        && !cluster.state().all_have(SINCE)
    {
        return Err(unsupported(
            "a node of the cluster runs a version without weighted routing".to_owned(),
        )
        .into());
    }
    let forced = awareness.force.get(&attribute);
    complete(
        &weights,
        forced.map_or(&[], Vec::as_slice),
        &attributes(&node, cluster.as_deref()),
        &attribute,
    )?;
    let going = node.decommission.get();
    let going = going.filter(|going| {
        let weight = weights.get(&going.value);
        going.attribute == attribute && weight.is_some_and(|weight| *weight != 0.0)
    });
    let check = |_: &Weights| match &going {
        Some(going) => Err(unsupported(format!(
            "weight for [{}] must be set to [0.0] as it is under decommission action",
            going.value
        ))),
        None => Ok(()),
    };
    node.weighted.change(version, &attribute, weights, check)?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `GET /_cluster/routing/awareness/{attribute}/weights`: the weights as text, and their version.
///
/// # Errors
///
/// 400 for an attribute that is not in `cluster.routing.allocation.awareness.attributes`.
#[utoipa::path(
    get,
    path = "/_cluster/routing/awareness/{attribute}/weights",
    params(("attribute" = String, Path, description = "An awareness attribute, such as `zone`.")),
    responses((status = 200, description = "`weights` and their `_version`."))
)]
pub async fn get(
    State(node): State<Arc<Node>>,
    Path(attribute): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, OpenSearchError> {
    params::check(&uri, &query, GET_PARAMS)?;
    params::boolean(&query, "local")?;
    let pretty = params::boolean(&query, "pretty")?.unwrap_or(false);
    check(&awareness(&node), &attribute)?;
    let weights = node.weighted.get();
    let shown: Map<String, Value> = weights
        .of(&attribute)
        .into_iter()
        .map(|(value, weight)| (value, format!("{weight:?}").into()))
        .collect();
    let body = json!({
        "weights": shown,
        "_version": weights.version,
        "discovered_cluster_manager": true,
    });
    Ok(render::json(&body, pretty))
}

/// Handles `DELETE /_cluster/routing/awareness/{attribute}/weights`: every node gets its share again.
///
/// # Errors
///
/// 409 for a version that is not the current one, 404 `resource_not_found_exception` without weights for `attribute`.
#[utoipa::path(
    delete,
    path = "/_cluster/routing/awareness/{attribute}/weights",
    params(("attribute" = String, Path, description = "An awareness attribute, such as `zone`.")),
    responses(
        (status = 200, description = "The weights are gone."),
        (status = 409, description = "The weights have another version."),
    )
)]
pub async fn delete(
    State(node): State<Arc<Node>>,
    Path(attribute): Path<String>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, OpenSearchError> {
    remove(&node, Some(&attribute), &uri, &query, &body)
}

/// Handles `DELETE /_cluster/routing/awareness/weights`: [`delete`] whatever the attribute is.
///
/// # Errors
///
/// As [`delete`].
#[utoipa::path(
    delete,
    path = "/_cluster/routing/awareness/weights",
    responses((status = 200, description = "The weights are gone."))
)]
pub async fn delete_any(
    State(node): State<Arc<Node>>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, OpenSearchError> {
    remove(&node, None, &uri, &query, &body)
}

fn remove(
    node: &Node,
    attribute: Option<&str>,
    uri: &Uri,
    query: &[(String, String)],
    body: &[u8],
) -> Result<Response, OpenSearchError> {
    params::check(uri, query, PARAMS)?;
    let pretty = params::boolean(query, "pretty")?.unwrap_or(false);
    let version = body::delete(body)?;
    node.weighted
        .change(version, "", BTreeMap::new(), |weights| {
            let named = attribute.is_none_or(|attribute| weights.attribute == attribute);
            if named && !weights.values.is_empty() {
                return Ok(());
            }
            Err(IndexError::of(
                ErrorKind::ResourceNotFoundException,
                format!(
                    "weighted routing metadata does not have weights set for awareness attribute {}",
                    attribute.unwrap_or("null")
                ),
            ))
        })?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}
