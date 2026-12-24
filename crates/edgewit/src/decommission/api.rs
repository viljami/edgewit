//! `PUT /_cluster/decommission/awareness/{attribute}/{value}`, its `_status`, and `DELETE
//! /_cluster/decommission/awareness` (ADR 0212).
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-decommission/>

use std::{sync::Arc, time::Duration};

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    error::{ErrorKind, IndexError},
    id, units,
};
use serde_json::json;

use super::{Decommission, Status};
use crate::{
    cluster::{Cluster, quorum},
    error::OpenSearchError,
    node::Node,
    params, render,
    weighted::{SINCE, api::awareness},
};

/// How long the nodes drain unless the request says.
const DELAY: Duration = Duration::from_secs(120);

const PUT_PARAMS: &[&str] = &[
    "delay_timeout",
    "no_delay",
    "timeout",
    "cluster_manager_timeout",
    "master_timeout",
];
const DELETE_PARAMS: &[&str] = &["timeout", "cluster_manager_timeout", "master_timeout"];
const GET_PARAMS: &[&str] = &["local", "cluster_manager_timeout", "master_timeout"];

type Params = Query<Vec<(String, String)>>;

/// OpenSearch's refusal to take `asked` out.
fn failed(asked: &Decommission, reason: &str) -> IndexError {
    IndexError::of(
        ErrorKind::DecommissioningFailedException,
        format!("[{asked}] {reason}"),
    )
}

/// How long the nodes drain.
fn delay(query: &[(String, String)]) -> Result<Duration, OpenSearchError> {
    let at_once = params::boolean(query, "no_delay")?.unwrap_or(false);
    let delay = match params::last(query, "delay_timeout") {
        Some(text) => units::time_value("delay_timeout", text)?.unwrap_or(DELAY),
        None if at_once => return Ok(Duration::ZERO),
        None => return Ok(DELAY),
    };
    if at_once {
        // OpenSearch's text, brackets and all.
        return Err(IndexError::validation(&format!(
            "Invalid decommission request. no_delay is true and delay_timeout is set to {}] Seconds",
            delay.as_secs()
        ))
        .into());
    }
    Ok(delay)
}

/// Refuses an attribute the cluster settings do not force the values of.
fn check_forced(node: &Node, asked: &Decommission) -> Result<(), IndexError> {
    let awareness = awareness(node);
    if !awareness.attributes.contains(&asked.attribute) {
        let reason = "invalid awareness attribute requested for decommissioning";
        return Err(failed(asked, reason));
    }
    if awareness.force.contains_key(&asked.attribute) {
        return Ok(());
    }
    let forced = awareness.force.iter();
    let forced: Vec<String> = forced
        .map(|(attribute, values)| format!("{attribute}=[{}]", values.join(", ")))
        .collect();
    Err(failed(
        asked,
        &format!(
            "forced awareness attribute [{{{}}}] doesn't have the decommissioning attribute",
            forced.join(", ")
        ),
    ))
}

/// Refuses a second request while a zone is out or on its way there.
fn check_idle(current: Option<&Decommission>, asked: &Decommission) -> Result<(), IndexError> {
    let Some(current) = current else {
        return Ok(());
    };
    let reason = if (&current.attribute, &current.value) == (&asked.attribute, &asked.value) {
        format!("same request is already in status [{}]", current.status)
    } else if current.status == Status::Successful {
        format!(
            "one awareness attribute [{current}] already successfully decommissioned, recommission before triggering another decommission"
        )
    } else {
        format!(
            "there's an inflight decommission request for attribute [{current}] is in progress, cannot process this request"
        )
    };
    Err(failed(asked, &reason))
}

/// Refuses a zone that still gets searches.
fn check_weight(node: &Node, asked: &Decommission) -> Result<(), IndexError> {
    let weights = node.weighted.get().of(&asked.attribute);
    if weights.is_empty() {
        let reason = format!(
            "no weights are specified to attribute [{}]",
            asked.attribute
        );
        return Err(failed(asked, &reason));
    }
    match weights.get(&asked.value) {
        Some(weight) if *weight != 0.0 => {
            let reason = format!(
                "weight for decommissioned attribute is expected to be [0.0] but found [{weight:?}]"
            );
            Err(failed(asked, &reason))
        }
        _ => Ok(()),
    }
}

/// Refuses a zone without nodes, and one without which nobody could be the cluster manager.
fn check_members(cluster: Option<&Cluster>, asked: &Decommission) -> Result<(), IndexError> {
    let Some(cluster) = cluster else {
        return Err(failed(asked, "this node is not part of a cluster"));
    };
    let state = cluster.state();
    if !state.all_have(SINCE) {
        let reason = "a node of the cluster runs a version that cannot take a zone out";
        return Err(failed(asked, reason));
    }
    let covered = |attributes| asked.covers(attributes);
    if !state
        .members
        .values()
        .any(|member| covered(&member.attributes))
    {
        // OpenSearch refuses it with a text about the parameters of another API.
        return Err(IndexError::illegal_argument(format!(
            "no node has [{}] for the attribute [{}]",
            asked.value, asked.attribute
        )));
    }
    let mut left = state.live_members().filter(|member| {
        let excluded = state.voting_exclusions.contains(&member.id);
        member.is_manager() && !excluded && !covered(&member.attributes)
    });
    if left.next().is_none() {
        let reason = "no cluster-manager-eligible node would be left to vote";
        return Err(failed(asked, reason));
    }
    let going = state.members.values();
    let going = going.filter(|member| covered(&member.attributes));
    let going = going.map(|member| member.raft_id).collect();
    if !quorum::stays(&state, &quorum::voting(cluster), &going) {
        return Err(failed(asked, quorum::TOO_FEW));
    }
    Ok(())
}

/// Handles `PUT /_cluster/decommission/awareness/{attribute}/{value}`: takes the nodes with this value out of service.
/// The answer comes at once; `_status` tells how far it is.
///
/// # Errors
///
/// 400 `decommissioning_failed_exception` for an attribute without forced values, a value whose weight is not 0, or
/// while another is out.
#[utoipa::path(
    put,
    path = "/_cluster/decommission/awareness/{attribute}/{value}",
    params(
        ("attribute" = String, Path, description = "An awareness attribute, such as `zone`."),
        ("value" = String, Path, description = "The value whose nodes go."),
        ("delay_timeout" = Option<String>, Query, description = "How long the nodes finish what they were asked (default `120s`)."),
        ("no_delay" = Option<bool>, Query, description = "Whether they go at once."),
    ),
    responses(
        (status = 200, description = "The nodes are on their way out."),
        (status = 400, description = "The zone still gets searches, or another one is out."),
    )
)]
pub async fn put(
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path((attribute, value)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, OpenSearchError> {
    params::check(&uri, &query, PUT_PARAMS)?;
    let pretty = params::boolean(&query, "pretty")?.unwrap_or(false);
    let delay = delay(&query)?;
    let asked = Decommission {
        attribute,
        value,
        status: Status::Init,
        request: id::generate().map_err(IndexError::from)?,
        delay_ms: u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
        until: 0,
    };
    check_forced(&node, &asked)?;
    check_idle(node.decommission.get().as_ref(), &asked)?;
    check_weight(&node, &asked)?;
    check_members(cluster.as_deref(), &asked)?;
    let kept = node.decommission.set(Some(asked));
    kept.map_err(IndexError::from)?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `GET /_cluster/decommission/awareness/{attribute}/_status`: the value that is out or on its way there, and
/// `INIT`, `DRAINING` or `SUCCESSFUL`.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_cluster/decommission/awareness/{attribute}/_status",
    params(("attribute" = String, Path, description = "An awareness attribute, such as `zone`.")),
    responses((status = 200, description = "The value and its status; empty when none is out."))
)]
pub async fn status(
    State(node): State<Arc<Node>>,
    Path(attribute): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, OpenSearchError> {
    params::check(&uri, &query, GET_PARAMS)?;
    params::boolean(&query, "local")?;
    let pretty = params::boolean(&query, "pretty")?.unwrap_or(false);
    let current = node.decommission.get();
    let body = match current.filter(|current| current.attribute == attribute) {
        Some(current) => json!({ current.value: current.status.to_string() }),
        None => json!({}),
    };
    Ok(render::json(&body, pretty))
}

/// Handles `DELETE /_cluster/decommission/awareness`: brings the nodes back.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    delete,
    path = "/_cluster/decommission/awareness",
    responses((status = 200, description = "No zone is out of service."))
)]
pub async fn delete(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, OpenSearchError> {
    params::check(&uri, &query, DELETE_PARAMS)?;
    let pretty = params::boolean(&query, "pretty")?.unwrap_or(false);
    node.decommission.set(None).map_err(IndexError::from)?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}
