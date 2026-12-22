//! Cross-cluster replication (ADR 0087): `_plugins/_replication/{index}/_start`, `_pause`, `_resume`, `_stop` and
//! `_status`, as OpenSearch's replication plugin answers them. A follower index pulls its leader index from a remote
//! cluster (ADR 0085) through the leader's change feed; [`follow`] replays it, [`leader`] answers it.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/replication-plugin/api/>

pub mod follow;
pub mod leader;
pub mod store;

use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, Method, Uri},
    response::Response,
};
use edgewit_core::{
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
};
use serde_json::{Value, json};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    cluster::{Cluster, ccs::RemoteUser},
    documented,
    error::OpenSearchError,
    indices::blocking,
    params, remote, render,
    security::Caller,
    state::AppState,
};
use store::{Follower, Status, USER_INITIATED};

/// The header of the replay's `_bulk`, the one writer of follower indices. Only the cluster manager sets it; a
/// client's request loses it.
pub const REPLAY: &str = "x-edgewit-replication-replay";

/// Whether `headers` mark a replay.
#[must_use]
pub fn is_replay(headers: &HeaderMap) -> bool {
    headers.contains_key(REPLAY)
}

/// The replication routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::PUT], routes!(start)))
        .routes(documented(&[Method::POST], routes!(pause)))
        .routes(documented(&[Method::POST], routes!(resume)))
        .routes(documented(&[Method::POST], routes!(stop)))
        .routes(documented(&[Method::GET], routes!(status)))
}

/// Handles `PUT /_plugins/_replication/{index}/_start`: makes `index` a follower of `leader_alias:leader_index`.
///
/// # Errors
///
/// 400 outside a cluster, for a missing field, a follower index that exists or a replicated leader; 404 for a
/// missing remote cluster or leader index; the leader's 403; 500 for a leader that does not answer.
#[utoipa::path(
    put,
    path = "/_plugins/_replication/{index}/_start",
    params(("index" = String, Path, description = "The follower index to create.")),
    responses((status = 200, description = "`acknowledged`."))
)]
pub async fn start(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(
        &uri,
        &query,
        &["wait_for_restore", "cluster_manager_timeout"],
    )?;
    let pretty = render::is_pretty(&query)?;
    let cluster = in_cluster(state.cluster.as_ref())?;
    let (alias, leader_index) = parse_start(&body)?;
    edgewit_core::name::validate(&index).map_err(OpenSearchError::from)?;
    let Some(remote) = remote::configured(&cluster.settings.flat()).remove(&alias) else {
        return Err(no_such_remote(&alias));
    };
    let user = caller.map(|caller| RemoteUser::of(&caller.0.0.user));
    let ask = leader::Ask {
        index: leader_index.clone(),
        since: None,
        size: 0,
        user: user.clone(),
    };
    let leader = match leader::ask(cluster, &remote, leader::INDEX, &ask).await {
        Ok(leader::Answer::Index(text)) => serde_json::from_str::<IndexMeta>(&text)
            .map_err(|err| OpenSearchError::from(IndexError::from(std::io::Error::other(err))))?,
        Ok(_) => return Err(leader::failed(500, "the leader answered something else")),
        Err(response) if response.status().as_u16() == 404 => {
            return Err(OpenSearchError::from(IndexError::not_found(&format!(
                "{alias}:{leader_index}"
            )))
            .into());
        }
        Err(response) => return Err(response),
    };
    if leader.settings.follower_of.is_some() {
        return Err(illegal(format!(
            "Cannot Replicate a Replicated Index {leader_index}"
        )));
    }
    let engine = Arc::clone(&state.engine);
    let dir = state.node.data_dir.clone();
    blocking(move || {
        if engine.catalog().contains(&index) {
            return Err(IndexError::illegal_argument(format!(
                "Cant use same index again for replication. Delete the index:{index}"
            )));
        }
        let mut meta = engine.new_index(&index, &follower_body(&leader))?;
        meta.settings.follower_of = Some(leader.name.clone());
        engine.create_index(&meta)?;
        let mut followers = store::load(&dir)?;
        let generation = followers.get(&index).map_or(0, |old| old.generation) + 1;
        followers.insert(
            index,
            Follower {
                leader_alias: alias,
                leader_index,
                status: Status::Bootstrapping,
                reason: USER_INITIATED.to_owned(),
                cursor: None,
                leader_visible: 0,
                user,
                generation,
            },
        );
        Ok(store::save(&dir, &followers)?)
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// The create body of a follower of `leader`: its shards, replicas, refresh interval and mappings.
fn follower_body(leader: &IndexMeta) -> Vec<u8> {
    let mut settings = json!({
        "index.number_of_shards": leader.settings.number_of_shards,
        "index.number_of_replicas": leader.settings.number_of_replicas,
    });
    if let Some(interval) = &leader.settings.refresh_interval {
        settings["index.refresh_interval"] = json!(interval);
    }
    let mappings = edgewit_core::render::index(leader)["mappings"].clone();
    json!({"settings": settings, "mappings": mappings})
        .to_string()
        .into_bytes()
}

/// `leader_alias` and `leader_index` of a `_start` body, with the plugin's refusal when either is missing.
fn parse_start(body: &[u8]) -> Result<(String, String), OpenSearchError> {
    let body: Value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(body).map_err(|err| {
            OpenSearchError::from(IndexError::of(
                ErrorKind::JsonParseException,
                err.to_string(),
            ))
        })?
    };
    let field = |name: &str| body.get(name).and_then(Value::as_str).map(str::to_owned);
    let (alias, index) = (field("leader_alias"), field("leader_index"));
    let missing: Vec<&str> = [("leader_alias", &alias), ("leader_index", &index)]
        .into_iter()
        .filter(|(_, value)| value.is_none())
        .map(|(name, _)| name)
        .collect();
    if let (Some(alias), Some(index)) = (alias, index) {
        if let Some(roles) = body.get("use_roles")
            && (roles.get("leader_cluster_role").is_none()
                || roles.get("follower_cluster_role").is_none())
        {
            return Err(IndexError::validation(
                "Need roles for leader_cluster_role and follower_cluster_role",
            )
            .into());
        }
        return Ok((alias, index));
    }
    Err(IndexError::validation(&format!(
        "Mandatory params [{}] are missing for the request",
        missing.join(", ")
    ))
    .into())
}

/// Handles `POST /_plugins/_replication/{index}/_pause`, with an optional `reason`.
///
/// # Errors
///
/// 400 for an index that is not replicating or is paused; 500 while it bootstraps.
#[utoipa::path(
    post,
    path = "/_plugins/_replication/{index}/_pause",
    params(("index" = String, Path, description = "The follower index.")),
    responses((status = 200, description = "`acknowledged`."))
)]
pub async fn pause(
    State(state): State<AppState>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let reason = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|body| body.get("reason")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| USER_INITIATED.to_owned());
    change(&state, &index, &uri, &query, move |name, follower| {
        match follower.status {
            Status::Paused => Err(IndexError::of(
                ErrorKind::ResourceAlreadyExistsException,
                format!("Index {name} is already paused"),
            )),
            Status::Bootstrapping => Err(IndexError::of(
                ErrorKind::Exception,
                format!(
                    "Index is in restore phase currently for index: {name}. You can pause after restore completes."
                ),
            )),
            Status::Syncing => {
                follower.status = Status::Paused;
                follower.reason.clone_from(&reason);
                Ok(())
            }
        }
    })
    .await
}

/// Handles `POST /_plugins/_replication/{index}/_resume`.
///
/// # Errors
///
/// 400 for an index that is not replicating or is running.
#[utoipa::path(
    post,
    path = "/_plugins/_replication/{index}/_resume",
    params(("index" = String, Path, description = "The follower index.")),
    responses((status = 200, description = "`acknowledged`."))
)]
pub async fn resume(
    State(state): State<AppState>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    change(&state, &index, &uri, &query, |name, follower| {
        if follower.status != Status::Paused {
            return Err(IndexError::of(
                ErrorKind::ResourceAlreadyExistsException,
                format!("Replication on Index {name} is already running"),
            ));
        }
        follower.status = if follower.cursor.is_some() {
            Status::Syncing
        } else {
            Status::Bootstrapping
        };
        USER_INITIATED.clone_into(&mut follower.reason);
        Ok(())
    })
    .await
}

/// Handles `POST /_plugins/_replication/{index}/_stop`: the follower becomes an ordinary index.
///
/// # Errors
///
/// 400 for an index that is not replicating.
#[utoipa::path(
    post,
    path = "/_plugins/_replication/{index}/_stop",
    params(("index" = String, Path, description = "The follower index.")),
    responses((status = 200, description = "`acknowledged`."))
)]
pub async fn stop(
    State(state): State<AppState>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["cluster_manager_timeout"])?;
    let pretty = render::is_pretty(&query)?;
    in_cluster(state.cluster.as_ref())?;
    let engine = Arc::clone(&state.engine);
    let dir = state.node.data_dir.clone();
    blocking(move || {
        let mut followers = store::load(&dir)?;
        if followers.remove(&index).is_none() {
            return Err(not_replicating(&index));
        }
        if engine.catalog().contains(&index) {
            engine
                .catalog()
                .update(std::slice::from_ref(&index), |meta| {
                    meta.settings.follower_of = None;
                    Ok(())
                })?;
        }
        Ok(store::save(&dir, &followers)?)
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `GET /_plugins/_replication/{index}/_status`.
///
/// # Errors
///
/// 400 for a bad parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_replication/{index}/_status",
    params(("index" = String, Path, description = "The follower index.")),
    responses((status = 200, description = "`status`, `reason`, the leader and, while syncing, `syncing_details`."))
)]
pub async fn status(
    State(state): State<AppState>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["verbose"])?;
    let pretty = render::is_pretty(&query)?;
    let followers = store::load(&state.node.data_dir)
        .map_err(|err| OpenSearchError::from(IndexError::from(err)))?;
    let Some(follower) = followers.get(&index) else {
        return Ok(render::json(
            &json!({"status": "REPLICATION NOT IN PROGRESS"}),
            pretty,
        ));
    };
    let mut body = json!({
        "status": follower.status,
        "reason": follower.reason,
        "leader_alias": follower.leader_alias,
        "leader_index": follower.leader_index,
        "follower_index": index,
    });
    if follower.status == Status::Syncing {
        let shards = state
            .engine
            .catalog()
            .get(&index)
            .map_or(1, |meta| meta.settings.number_of_shards);
        let checkpoint = follower.follower_checkpoint(shards);
        body["syncing_details"] = json!({
            "leader_checkpoint": follower.leader_checkpoint(shards),
            "follower_checkpoint": checkpoint,
            "seq_no": checkpoint,
        });
    }
    Ok(render::json(&body, pretty))
}

/// Applies `edit` to the follower `index` and stores it, with a new generation.
async fn change(
    state: &AppState,
    index: &str,
    uri: &Uri,
    query: &[(String, String)],
    edit: impl Fn(&str, &mut Follower) -> Result<(), IndexError> + Send + 'static,
) -> Result<Response, Response> {
    params::check(uri, query, &["cluster_manager_timeout"])?;
    let pretty = render::is_pretty(query)?;
    in_cluster(state.cluster.as_ref())?;
    let (dir, index) = (state.node.data_dir.clone(), index.to_owned());
    blocking(move || {
        let mut followers = store::load(&dir)?;
        let Some(follower) = followers.get_mut(&index) else {
            return Err(not_replicating(&index));
        };
        edit(&index, follower)?;
        follower.generation += 1;
        Ok(store::save(&dir, &followers)?)
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// The cluster, or the refusal outside one.
fn in_cluster(cluster: Option<&Arc<Cluster>>) -> Result<&Arc<Cluster>, OpenSearchError> {
    cluster.ok_or_else(|| {
        OpenSearchError::illegal_argument(
            "cross-cluster replication needs cluster mode (ADR 0087): run this node as a cluster of one",
        )
    })
}

fn not_replicating(index: &str) -> IndexError {
    IndexError::illegal_argument(format!("No replication in progress for index:{index}"))
}

fn illegal(reason: String) -> Response {
    OpenSearchError::illegal_argument(reason).into()
}

/// OpenSearch's `no_such_remote_cluster_exception` (404).
fn no_such_remote(alias: &str) -> Response {
    let reason = format!("no such remote cluster: [{alias}]");
    let cause = json!({"type": "no_such_remote_cluster_exception", "reason": reason});
    leader::failed(
        404,
        &json!({"error": {"root_cause": [cause.clone()], "type": cause["type"], "reason": reason}, "status": 404})
            .to_string(),
    )
}
