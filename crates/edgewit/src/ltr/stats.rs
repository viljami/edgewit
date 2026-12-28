//! The numbers of learning to rank. Edgewit reads a model for each search and keeps none in memory, so those about the
//! caches are zero, and there is nothing to clear.

use std::{collections::BTreeSet, sync::atomic::Ordering};

use axum::http::Method;
use edgewit_core::search::ltr::stored::DEFAULT_STORE;
use edgewit_ltr::set;
use serde_json::{Map, Value, json};

use super::{Answer, Ask, GET, only, refuse, store, unknown};
use crate::{error::OpenSearchError, internal, nodes, render, sm_jobs::encode};

/// The numbers of the cluster, and those of each node.
const OF_CLUSTER: [&str; 2] = ["stores", "status"];
const OF_NODE: [&str; 3] = ["cache", "request_total_count", "request_error_count"];

/// How many sets of a store have their features counted: what one search may answer.
const MOST_SETS: usize = 10_000;

/// Handles `POST /_ltr/_clearcache`: there is no cache.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    post,
    path = "/_ltr/_clearcache",
    responses((status = 200, description = "Always, because models are read anew for each search."))
)]
pub fn clear(ask: &Ask) -> Answer {
    let pretty = ask.checked(&[])?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `GET /_ltr/_cachestats`: nothing is in a cache.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_ltr/_cachestats",
    responses((status = 200, description = "Zeros, because models are read anew for each search."))
)]
pub fn caches(ask: &Ask) -> Answer {
    let pretty = ask.checked(&[])?;
    let zero = json!({"ram": 0, "count": 0});
    let zeros = json!({"total": zero, "features": zero, "featuresets": zero, "models": zero});
    let node = &ask.state.node;
    let numbers =
        json!({"name": node.name, "hostname": node.bind.ip().to_string(), "stats": zeros});
    let mut shown = about(ask, true);
    shown.insert("all".to_owned(), zeros);
    shown.insert("stores".to_owned(), json!({}));
    shown.insert("nodes".to_owned(), json!({&node.id: numbers}));
    Ok(render::json(&Value::Object(shown), pretty))
}

/// Handles `GET /_plugins/_ltr/stats`: how much is in the stores, and how many queries used them on each node.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_ltr/stats",
    responses((status = 200, description = "The numbers."))
)]
pub async fn all(ask: &Ask) -> Answer {
    of_nodes(ask, "_all").await
}

/// Handles `GET /_plugins/_ltr/{node_id}/stats/{stat}`: some of the numbers, of some nodes.
///
/// # Errors
///
/// 400 for a number that there is not.
#[utoipa::path(
    get,
    path = "/_plugins/_ltr/{node_id}/stats/{stat}",
    params(
        ("node_id" = String, Path, description = "Node ids, names or patterns."),
        ("stat" = String, Path, description = "Names of numbers, or `_all`."),
    ),
    responses((status = 200, description = "Those numbers."), (status = 400, description = "No such number."))
)]
pub async fn of_nodes_stat(ask: &Ask, (nodes, names): (&str, &str)) -> Answer {
    let pretty = ask.checked(&["timeout"])?;
    let names: BTreeSet<&str> = names.split(',').filter(|name| !name.is_empty()).collect();
    let is_known = |name: &&str| OF_CLUSTER.contains(name) || OF_NODE.contains(name);
    if names.contains("_all") && names.len() > 1 {
        return Err(refuse(format!(
            "Request {} contains both _all and individual stats",
            ask.uri.path()
        )));
    }
    let is_all = names.is_empty() || names.contains("_all");
    let wrong: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| !is_known(name))
        .collect();
    if !is_all && !wrong.is_empty() {
        return Err(refuse(format!(
            "request [{}] contains unrecognized stat{}: [{}]",
            ask.uri.path(),
            if wrong.len() > 1 { "s" } else { "" },
            wrong.join("], [")
        )));
    }
    let is_wanted = |name: &str| is_all || names.contains(name);
    let is_here = nodes::selects(&ask.state.node, nodes);
    let mut shown = about(ask, is_here);
    if OF_CLUSTER.into_iter().any(is_wanted) {
        let mut stores = stores(ask).await?;
        stores.retain(|name, _| is_wanted(name));
        shown.append(&mut stores);
    }
    let mut nodes = Map::new();
    if is_here {
        let mut of_node = of_node(ask);
        of_node.retain(|name, _| is_wanted(name));
        nodes.insert(ask.state.node.id.clone(), Value::Object(of_node));
    }
    shown.insert("nodes".to_owned(), Value::Object(nodes));
    Ok(render::json(&Value::Object(shown), pretty))
}

/// Handles `GET /_plugins/_ltr/stats/{stat}`: some of the numbers.
///
/// # Errors
///
/// As [`of_nodes_stat`].
#[utoipa::path(
    get,
    path = "/_plugins/_ltr/stats/{stat}",
    params(("stat" = String, Path, description = "Names of numbers, or `_all`.")),
    responses((status = 200, description = "The numbers named."), (status = 400, description = "No such number."))
)]
pub async fn stat(ask: &Ask, names: &str) -> Answer {
    of_nodes_stat(ask, ("_all", names)).await
}

/// Handles `GET /_plugins/_ltr/{node_id}/stats`: the numbers of the stores and of some nodes.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_plugins/_ltr/{node_id}/stats",
    params(("node_id" = String, Path, description = "Node ids, names or patterns.")),
    responses((status = 200, description = "The numbers of the stores and of those nodes."))
)]
pub async fn of_nodes(ask: &Ask, nodes: &str) -> Answer {
    of_nodes_stat(ask, (nodes, "")).await
}

/// Answers about the nodes that `nodes` selects, or about all without any.
pub(super) async fn answer(ask: &Ask, nodes: Option<&str>, rest: &[&str]) -> Answer {
    match rest {
        [] | [_] if ask.method != Method::GET => Err(only(GET, ask)),
        [] => match nodes {
            Some(nodes) => of_nodes(ask, nodes).await,
            None => all(ask).await,
        },
        [names] => match nodes {
            Some(nodes) => of_nodes_stat(ask, (nodes, names)).await,
            None => stat(ask, names).await,
        },
        _ => Err(unknown(ask)),
    }
}

/// How each answer about nodes begins, where this one `is_asked` or not.
fn about(ask: &Ask, is_asked: bool) -> Map<String, Value> {
    let mut about = Map::new();
    let count = u8::from(is_asked);
    let nodes = json!({"total": count, "successful": count, "failed": 0});
    about.insert("_nodes".to_owned(), nodes);
    let name = json!(ask.state.node.cluster_name);
    about.insert("cluster_name".to_owned(), name);
    about
}

/// How many features the sets of the store in `index` have together.
async fn features(ask: &Ask, index: &str) -> Result<usize, OpenSearchError> {
    let body = json!({
        "size": MOST_SETS, "query": {"term": {"type": set::TYPE}}, "_source": ["featureset.features.name"]
    });
    let path = format!("/{}/_search", encode(index));
    let api = ask.state.node.api.get()?;
    let answer = internal::send(api, Method::POST, &path, Some(&body)).await?;
    let sets = answer["hits"]["hits"].as_array().into_iter().flatten();
    let sizes = sets.filter_map(|set| set["_source"]["featureset"]["features"].as_array());
    Ok(sizes.map(Vec::len).sum())
}

async fn of_store(ask: &Ask, index: &str) -> Result<Value, OpenSearchError> {
    let counts = store::counts(ask, index).await?;
    let count = |kind: &str| counts.get(kind).cloned().unwrap_or(json!(0));
    Ok(json!({
        "model_count": count("model"),
        "featureset_count": count("featureset"),
        "feature_count": features(ask, index).await?,
        "status": health(ask, index).await?,
    }))
}

async fn stores(ask: &Ask) -> Result<Map<String, Value>, OpenSearchError> {
    let mut stores = Map::new();
    for (index, _) in store::all(ask) {
        let Some(store) = store::unless_gone(of_store(ask, &index).await)? else {
            continue;
        };
        stores.insert(index, store);
    }
    let status = if stores.is_empty() {
        json!("green")
    } else {
        health(ask, &format!("{DEFAULT_STORE}*")).await?
    };
    let mut shown = Map::new();
    shown.insert("stores".to_owned(), Value::Object(stores));
    shown.insert("status".to_owned(), status);
    Ok(shown)
}

async fn health(ask: &Ask, indices: &str) -> Result<Value, OpenSearchError> {
    let api = ask.state.node.api.get()?;
    let indices = encode(indices);
    let path = format!("/_cluster/health/{indices}?expand_wildcards=open,hidden");
    let mut health = internal::send(api, Method::GET, &path, None).await?;
    Ok(health["status"].take())
}

fn of_node(ask: &Ask) -> Map<String, Value> {
    let zeros = json!({
        "eviction_count": 0, "miss_count": 0, "entry_count": 0, "memory_usage_in_bytes": 0, "hit_count": 0,
    });
    let counts = &ask.state.node.ltr;
    let mut shown = Map::new();
    let caches = json!({"feature": zeros, "featureset": zeros, "model": zeros});
    shown.insert("cache".to_owned(), caches);
    for (name, count) in [
        ("request_total_count", &counts.all),
        ("request_error_count", &counts.failed),
    ] {
        shown.insert(name.to_owned(), json!(count.load(Ordering::Relaxed)));
    }
    shown
}
