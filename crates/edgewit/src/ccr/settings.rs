//! The settings a follower index has beside its leader's (ADR 0406): `settings` in the body of `_start` and of an
//! auto-follow rule, and `PUT /_plugins/_replication/{index}/_update`, which replaces them as OpenSearch's replication
//! plugin does. A setting that a change leaves out goes back to the leader's.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/replication-plugin/settings/>

use std::{collections::BTreeMap, path::Path as Folder, sync::Arc};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    settings::Update,
};
use serde_json::{Map, Value, json};

use super::{begin, in_cluster, no_such_remote, not_replicating, store};
use crate::{
    cluster::{Cluster, route::changing},
    error::OpenSearchError,
    index_options,
    indices::blocking,
    params, remote, render,
    state::AppState,
};

/// `index.` keys and their values; `None` for the default whatever the leader has.
pub type Own = BTreeMap<String, Option<String>>;

const SHARDS: &str = "index.number_of_shards";

/// What the plugin never sets on a follower: it would stop the replay, or belongs to the leader's own nodes.
const PASSED_OVER: &[&str] = &[
    "index.blocks.metadata",
    "index.blocks.read",
    "index.blocks.read_only",
    "index.blocks.read_only_allow_delete",
    "index.blocks.write",
    "index.routing.allocation.enable",
    "index.routing.rebalance.enable",
    "index.soft_deletes.retention_lease.period",
    "index.write.wait_for_active_shards",
];

const TIMEOUTS: &[&str] = &["timeout", "master_timeout", "cluster_manager_timeout"];

/// The settings in `update` that a follower takes.
fn taken(update: &Update) -> Own {
    let entries = update.entries().iter();
    entries
        .filter(|(key, _)| !PASSED_OVER.contains(&key.as_str()))
        .cloned()
        .collect()
}

/// The `settings` object of a `_start` body or of an auto-follow rule; none without one.
///
/// # Errors
///
/// 400 for an unknown setting, a bad value and `number_of_shards`, which is the leader's.
pub fn of_body(body: &Value) -> Result<Own, IndexError> {
    let Some(settings) = body
        .get("settings")
        .filter(|settings| **settings != json!({}))
    else {
        return Ok(Own::new());
    };
    let update = Update::from_body(json!({ "settings": settings }).to_string().as_bytes())?;
    let own = taken(&update);
    if own.contains_key(SHARDS) {
        return Err(IndexError::illegal_argument(format!(
            "[{SHARDS}] of a follower index is that of its leader"
        )));
    }
    Ok(own)
}

/// Handles `PUT /_plugins/_replication/{index}/_update`: the body's settings replace those the follower had of its
/// own.
///
/// # Errors
///
/// 400 outside a cluster, for an unknown setting, a bad value, one that is fixed while the index is open, and an
/// index that is not replicating; the leader's error when a setting goes back to the leader's value.
#[utoipa::path(
    put,
    path = "/_plugins/_replication/{index}/_update",
    params(("index" = String, Path, description = "The follower index.")),
    responses((status = 200, description = "`acknowledged`."))
)]
pub async fn update(
    State(state): State<AppState>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[TIMEOUTS, index_options::OPTIONS].concat())?;
    for name in TIMEOUTS {
        params::time_value(&query, name)?;
    }
    let pretty = render::is_pretty(&query)?;
    let cluster = in_cluster(state.cluster.as_ref())?;
    let own = taken(&Update::from_body(&body).map_err(OpenSearchError::from)?);
    let (engine, node) = (&state.engine, &state.node);
    let (before, leaders) = leaders(cluster, &node.data_dir, &index, &own).await?;
    let (writer, dir) = (Arc::clone(engine), node.data_dir.clone());
    let change = async move {
        blocking(move || replace(&writer, &dir, &index, &before, own, &leaders))
            .await
            .map_or_else(axum::response::IntoResponse::into_response, |()| {
                render::json(&json!({"acknowledged": true}), pretty)
            })
    };
    let request = (&Method::PUT, uri.path());
    Ok(Box::pin(changing(cluster, engine, node, request, change)).await)
}

/// The settings the follower `index` has of its own, and the leader's for those that `own` leaves out. The leader is
/// asked only when there are any.
async fn leaders(
    cluster: &Cluster,
    dir: &Folder,
    index: &str,
    own: &Own,
) -> Result<(Own, Map<String, Value>), Response> {
    let mut followers =
        store::load(dir).map_err(|err| OpenSearchError::from(IndexError::from(err)))?;
    let follower = followers
        .remove(index)
        .ok_or_else(|| OpenSearchError::from(not_replicating(index)))?;
    let mut back = Map::new();
    if follower.settings.keys().any(|key| !own.contains_key(key)) {
        let alias = &follower.leader_alias;
        let remote = remote::configured(&cluster.settings.flat())
            .remove(alias)
            .ok_or_else(|| no_such_remote(alias))?;
        let start = begin::Start {
            index: index.to_owned(),
            leader_index: follower.leader_index,
            user: follower.user,
            settings: Own::new(),
        };
        let leader = begin::ask(cluster, &remote, &start).await?;
        back = begin::leader_settings(&leader);
    }
    Ok((follower.settings, back))
}

/// What to change for a follower that had `before` and is to have `own`: each setting of `own`, and for each that it
/// leaves out the one in `leaders`, or the default.
fn difference(before: &Own, own: &Own, leaders: &Map<String, Value>) -> Map<String, Value> {
    let back = before.keys().filter(|key| !own.contains_key(*key));
    let back = back.map(|key| (key.clone(), leaders.get(key).cloned().unwrap_or_default()));
    let own = own.iter().map(|(key, value)| (key.clone(), json!(value)));
    back.chain(own).collect()
}

/// Gives the follower `index` the settings `own` instead of `before`, and stores them.
fn replace(
    engine: &Engine,
    dir: &Folder,
    index: &str,
    before: &Own,
    own: Own,
    leaders: &Map<String, Value>,
) -> Result<(), IndexError> {
    let mut followers = store::load(dir)?;
    let follower = followers
        .get_mut(index)
        .ok_or_else(|| not_replicating(index))?;
    if follower.settings != *before {
        return Err(IndexError::of(
            ErrorKind::IllegalStateException,
            format!("the settings of [{index}] changed at the same time, send them again"),
        ));
    }
    let changes = difference(before, &own, leaders);
    if !changes.is_empty() {
        let update = Update::from_body(Value::from(changes).to_string().as_bytes())?;
        crate::settings::change(engine, index, &update, |_, _| ())?;
    }
    follower.settings = own;
    Ok(store::save(dir, &followers)?)
}

#[cfg(test)]
mod tests;
