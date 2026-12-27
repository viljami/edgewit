//! `POST` and `DELETE /_cluster/voting_config_exclusions` (ADR 0022): taking cluster-manager-eligible nodes out of
//! the voting configuration before they are shut down, and forgetting them once they are gone.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-voting-configuration-exclusions/>

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use axum::{
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_cluster::openraft::ChangeMembers;
use edgewit_cluster::{ClusterState, Command};
use edgewit_core::error::{ErrorKind, IndexError};

use crate::{
    cluster::{Cluster, quorum},
    error::OpenSearchError,
    params,
};

/// OpenSearch's default `cluster.max_voting_config_exclusions`.
const MAX_EXCLUSIONS: usize = 10;

/// How long `DELETE` waits for excluded nodes to leave by default (OpenSearch's `timeout`).
const WAIT_FOR_REMOVAL: Duration = Duration::from_secs(30);

fn bad(reason: impl Into<String>) -> Response {
    OpenSearchError::from(IndexError::illegal_argument(reason)).into_response()
}

fn failed(reason: impl Into<String>) -> Response {
    OpenSearchError::from(IndexError::of(ErrorKind::ClusterBlockException, reason)).into_response()
}

fn cluster_of(cluster: Option<Arc<Cluster>>) -> Result<Arc<Cluster>, Response> {
    cluster.ok_or_else(|| {
        bad("this node is not part of a cluster: set discovery.seed_hosts to start one (ADR 0022)")
    })
}

/// The members `node_names` or `node_ids` name, by node id.
fn named(state: &ClusterState, query: &[(String, String)]) -> Result<BTreeSet<String>, Response> {
    let list = |name: &str| {
        params::last(query, name).map(|value| {
            value
                .split(',')
                .filter(|entry| !entry.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
    };
    let (names, ids) = (list("node_names"), list("node_ids"));
    let by_name = match (&names, &ids) {
        (Some(_), None) => true,
        (None, Some(_)) => false,
        _ => {
            return Err(bad(
                "Please set node identifiers correctly. One and only one of [node_name], [node_names] and [node_ids] has to be set",
            ));
        }
    };
    let mut found = BTreeSet::new();
    for entry in names.or(ids).unwrap_or_default() {
        let Some(member) = state
            .members
            .values()
            .find(|member| entry == *if by_name { &member.name } else { &member.id })
        else {
            return Err(bad(format!(
                "node [{entry}] is not a member of the cluster"
            )));
        };
        if !member.is_manager() {
            return Err(bad(format!(
                "node [{entry}] is not cluster-manager-eligible, so it does not vote"
            )));
        }
        found.insert(member.id.clone());
    }
    Ok(found)
}

/// Handles `POST /_cluster/voting_config_exclusions/{node_name}`, the older form of [`add`].
///
/// # Errors
///
/// Those of [`add`].
#[utoipa::path(
    post,
    path = "/_cluster/voting_config_exclusions/{node_name}",
    params(("node_name" = String, Path, description = "The nodes to exclude, by name.")),
    responses((status = 200, description = "The nodes no longer vote."))
)]
pub async fn add_named(
    cluster: State<Option<Arc<Cluster>>>,
    Path(names): Path<String>,
    uri: Uri,
    Query(mut query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["timeout"])?;
    query.push(("node_names".to_owned(), names));
    add(cluster, uri, Query(query)).await
}

/// Handles `POST /_cluster/voting_config_exclusions`: the nodes named stop voting; they stay members.
///
/// # Errors
///
/// 400 when no node or an unknown node is named, when the exclusions would exceed 10 or leave voters most of which
/// are away, or on a single node.
#[utoipa::path(
    post,
    path = "/_cluster/voting_config_exclusions",
    params(
        ("node_names" = Option<String>, Query, description = "The nodes to exclude, by name."),
        ("node_ids" = Option<String>, Query, description = "The nodes to exclude, by id."),
    ),
    responses((status = 200, description = "The nodes no longer vote."))
)]
pub async fn add(
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["node_names", "node_ids", "timeout"])?;
    params::time_value(&query, "timeout")?;
    let cluster = cluster_of(cluster)?;
    let state = cluster.state();
    let adding = named(&state, &query)?;
    let mut exclusions = state.voting_exclusions.clone();
    exclusions.extend(adding.iter().cloned());
    if exclusions.len() > MAX_EXCLUSIONS {
        return Err(bad(format!(
            "add voting config exclusions request would add [{}] exclusions to the existing [{}] which would exceed the maximum of [{MAX_EXCLUSIONS}] set by [cluster.max_voting_config_exclusions]",
            adding.len(),
            state.voting_exclusions.len()
        )));
    }
    let voters = state
        .members
        .values()
        .filter(|member| member.is_manager() && !exclusions.contains(&member.id))
        .count();
    if voters == 0 {
        return Err(bad(
            "add voting config exclusions request would leave no cluster-manager-eligible node to vote",
        ));
    }
    let voting = quorum::voting(&cluster);
    let going = adding.iter().filter_map(|id| state.members.get(id));
    let going: BTreeSet<u64> = going.map(|member| member.raft_id).collect();
    if !quorum::stays(&state, &voting, &going) {
        return Err(bad(quorum::TOO_FEW));
    }
    // The state first: a node that joins again meanwhile is not made a voter.
    cluster
        .propose(Command::Exclude(exclusions))
        .await
        .map_err(failed)?;
    let raft_ids: BTreeSet<u64> = going.intersection(&voting).copied().collect();
    if !raft_ids.is_empty() {
        cluster
            .raft
            .change_membership(ChangeMembers::RemoveVoters(raft_ids), true)
            .await
            .map_err(|err| failed(err.to_string()))?;
    }
    Ok(StatusCode::OK.into_response())
}

/// Handles `DELETE /_cluster/voting_config_exclusions`: excluded nodes that have left are removed from the cluster
/// for good; any still here vote again. With `wait_for_removal` (the default) it first waits for them to leave.
///
/// # Errors
///
/// 400 on a single node; 503 when an excluded node does not leave in time, or when a node that left holds the only
/// copy of a shard (it is kept, so its data is not lost).
#[utoipa::path(
    delete,
    path = "/_cluster/voting_config_exclusions",
    params(("wait_for_removal" = Option<bool>, Query, description = "Wait for the excluded nodes to leave first (default true).")),
    responses((status = 200, description = "No node is excluded any more."))
)]
pub async fn clear(
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["wait_for_removal", "timeout"])?;
    params::time_value(&query, "timeout")?;
    let wait = params::boolean(&query, "wait_for_removal")?.unwrap_or(true);
    let cluster = cluster_of(cluster)?;
    if wait {
        let deadline = tokio::time::Instant::now() + WAIT_FOR_REMOVAL;
        loop {
            let state = cluster.state();
            if state
                .voting_exclusions
                .iter()
                .all(|id| !state.live.contains(id))
            {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(failed(format!(
                    "timed out waiting for removal of nodes; if nodes should not be removed, set wait_for_removal to false. {:?}",
                    state.voting_exclusions
                )));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
    let state = cluster.state();
    let (gone, here): (Vec<&String>, Vec<&String>) = state
        .voting_exclusions
        .iter()
        .partition(|id| !state.live.contains(*id));
    for id in &gone {
        let sole: Vec<String> = state
            .allocation
            .iter()
            .filter(|(_, shards)| {
                shards
                    .iter()
                    .any(|copies| copies.primary.as_ref() == Some(id))
            })
            .filter_map(|(uuid, _)| {
                state
                    .metadata
                    .indices
                    .get(uuid)
                    .map(|index| index.name.clone())
            })
            .collect();
        if !sole.is_empty() {
            return Err(failed(format!(
                "node [{id}] holds the only copy of shards of {sole:?}: start it again, or delete those indices, before removing it"
            )));
        }
    }
    let member = |id: &String| state.members.get(id).map(|member| member.raft_id);
    let back: BTreeSet<u64> = here.iter().copied().filter_map(member).collect();
    let removed: BTreeSet<u64> = gone.iter().copied().filter_map(member).collect();
    let mut changes = Vec::new();
    if !back.is_empty() {
        changes.push(ChangeMembers::AddVoterIds(back));
    }
    if !removed.is_empty() {
        changes.push(ChangeMembers::RemoveNodes(removed));
    }
    for change in changes {
        cluster
            .raft
            .change_membership(change, true)
            .await
            .map_err(|err| failed(err.to_string()))?;
    }
    for id in gone {
        cluster
            .propose(Command::Remove(id.clone()))
            .await
            .map_err(failed)?;
    }
    cluster
        .propose(Command::Exclude(BTreeSet::new()))
        .await
        .map_err(failed)?;
    Ok(StatusCode::OK.into_response())
}
