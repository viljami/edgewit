//! `_refresh`, `_flush`, `_forcemerge` and `_cache/clear` in a cluster: every data node runs them on the copies it
//! holds, and the node that was asked adds up what they answer.

use axum::{
    body::to_bytes,
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_cluster::{ClusterState, Member};
use edgewit_core::catalog::IndexMeta;
use serde_json::Value;

use super::background::last;
use crate::copies::{Counted, Failure, Indices, Style, named};

/// The cluster's answer to `uri` about `indices`, from this node's own and the `others`'.
pub(super) async fn merge(
    state: &ClusterState,
    uri: &Uri,
    Indices(indices): Indices,
    here: Response,
    others: impl Iterator<Item = (&Member, Response)>,
) -> Response {
    let mut counted = Counted::default();
    for (member, answer) in [(None, here)]
        .into_iter()
        .chain(others.map(|(member, answer)| (Some(member), answer)))
    {
        let status = answer.status();
        let Ok(bytes) = to_bytes(answer.into_body(), usize::MAX).await else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        let body: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        if body["_shards"].is_object() {
            add(&mut counted, &body["_shards"]);
        } else if let Some(member) = member
            && status != StatusCode::NOT_FOUND
        {
            unanswered(&mut counted, state, &indices, member, (status, &body));
        }
    }
    let style = match uri.path().rsplit('/').next() {
        Some("_refresh") => Style::Status,
        Some("synced") => Style::Synced,
        Some("_upgrade") => Style::Upgraded,
        _ if uri.path().contains("/_refresh_search_analyzers/") => Style::Analyzers,
        _ => Style::Told,
    };
    let pretty = last(uri, "pretty").is_some_and(|value| value != "false");
    counted.answer(&indices, style, pretty)
}

/// Adds the `_shards` of a node's answer.
fn add(counted: &mut Counted, shards: &Value) {
    let count = |key: &str| shards[key].as_u64().unwrap_or(0);
    counted.done += count("successful");
    counted.failed += count("failed");
    for failure in shards["failures"].as_array().into_iter().flatten() {
        let (Some(index), Some(status)) = (failure["index"].as_str(), failure["status"].as_str())
        else {
            continue;
        };
        let failure = Failure {
            shard: failure["shard"].as_u64().unwrap_or(0),
            status: named(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            reason: failure["reason"].clone(),
        };
        // `failed` counts it already.
        counted.fail(index, 0, failure);
    }
}

/// Counts every active copy `member` holds of `indices` as failed: the node did not run the request.
fn unanswered(
    counted: &mut Counted,
    state: &ClusterState,
    indices: &[IndexMeta],
    member: &Member,
    (status, body): (StatusCode, &Value),
) {
    let mut reason = body["error"].clone();
    if let Some(error) = reason.as_object_mut() {
        error.remove("root_cause");
    }
    for meta in indices {
        let held: Vec<u32> = (0..meta.settings.number_of_shards)
            .filter(|shard| {
                state.copies(&meta.uuid, *shard).is_some_and(|copies| {
                    copies.primary.as_ref() == Some(&member.id)
                        || copies.in_sync.contains(&member.id)
                        || copies.search.started.contains(&member.id)
                })
            })
            .collect();
        if let Some(first) = held.first() {
            let failure = Failure {
                shard: (*first).into(),
                status,
                reason: reason.clone(),
            };
            counted.fail(&meta.name, held.len() as u64, failure);
        }
    }
}

#[cfg(test)]
mod tests;
