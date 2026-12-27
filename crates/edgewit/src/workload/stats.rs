//! What the nodes counted of each group: `GET /_wlm/stats`.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/workload-management/wlm-feature-overview/#workload-management-stats-api>

use std::collections::BTreeMap;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::error::IndexError;
use futures_util::future::join_all;
use serde_json::{Map, Value, json};

use super::{
    between::{Answer, Ask, ask},
    tally::Counts,
};
use crate::{
    error::OpenSearchError,
    nodes::{selects, selects_member},
    params, render,
    state::AppState,
};

type Params = Query<Vec<(String, String)>>;

/// The parameters. All but `v` count for the pages of `_list/wlm_stats` only.
pub(crate) const PARAMS: &[&str] = &["size", "sort", "order", "next_token"];

/// Which rows a page of `_list/wlm_stats` has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Paging {
    pub size: usize,
    /// By the group first, not by the node.
    pub by_group: bool,
    pub descending: bool,
}

impl Paging {
    /// Reads `size`, `sort` and `order`.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 for one that it does not take.
    pub(crate) fn read(query: &[(String, String)]) -> Result<Self, OpenSearchError> {
        let size = params::int(query, "size")?.unwrap_or(10);
        if !(1..=100).contains(&size) {
            let reason = "Invalid value for 'size'. Allowed range: 1 to 100";
            return Err(IndexError::parse(reason).into());
        }
        let refused = |reason: &str, cause: String| {
            let cause = IndexError::illegal_argument(cause);
            OpenSearchError::from(IndexError::parse(reason).with_caused_by(cause))
        };
        let sort = params::last(query, "sort").unwrap_or("node_id");
        let by_group = match sort.to_ascii_lowercase().as_str() {
            "node_id" => false,
            "workload_group" => true,
            _ => {
                return Err(refused(
                    "Invalid value for 'sort'. Allowed: 'node_id', 'workload_group'",
                    format!("Invalid sort field: {sort}. Allowed values: workload_group, node_id"),
                ));
            }
        };
        let order = params::last(query, "order").unwrap_or("asc");
        let descending = match order.to_ascii_lowercase().as_str() {
            "asc" => false,
            "desc" => true,
            _ => {
                return Err(refused(
                    "Invalid value for 'order'. Allowed: 'asc', 'desc'",
                    format!("Invalid sort order: {order}. Allowed values: asc, desc"),
                ));
            }
        };
        Ok(Self {
            size: usize::try_from(size).unwrap_or(1),
            by_group,
            descending,
        })
    }
}

/// What the nodes counted, or why one did not say, by the id of the node.
pub(crate) type Answers = Vec<(String, Result<BTreeMap<String, Counts>, Value>)>;

/// The counts of `groups`, a comma list of ids, on the nodes that `nodes` selects; of all without either.
pub(crate) async fn gather(
    state: &AppState,
    (nodes, groups): (Option<&str>, Option<&str>),
) -> Answers {
    let node = &state.node;
    let answers: Answers = if let Some(cluster) = &state.cluster {
        let manager = cluster.manager().map(|member| member.id);
        let now = cluster.state();
        let members = now.live_members().filter(|member| {
            let is_manager = manager.as_ref() == Some(&member.id);
            nodes.is_none_or(|list| selects_member(member, is_manager, &cluster.local.id, list))
        });
        let asked = members.map(async |member| {
            if member.id == cluster.local.id {
                return (member.id.clone(), Ok(node.workload.counts()));
            }
            let answer = match ask(cluster, member, &Ask::Counts).await {
                Ok(Answer::Counts(counts)) => Ok(counts),
                Ok(_) => Err("the node answered something else".to_owned()),
                Err(reason) => Err(reason),
            };
            let failed = |reason| json!({"type": "node_not_connected_exception", "reason": reason});
            (member.id.clone(), answer.map_err(failed))
        });
        join_all(asked).await
    } else if nodes.is_none_or(|list| selects(node, list)) {
        vec![(node.id.clone(), Ok(node.workload.counts()))]
    } else {
        Vec::new()
    };
    let answers = answers.into_iter();
    answers
        .map(|(id, counts)| (id, counts.and_then(|counts| only(counts, groups))))
        .collect()
}

/// Those of `counts` that `groups` names, all of which have to be there.
fn only(
    mut counts: BTreeMap<String, Counts>,
    groups: Option<&str>,
) -> Result<BTreeMap<String, Counts>, Value> {
    let ids: Vec<&str> = groups
        .unwrap_or("_all")
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .collect();
    if ids.is_empty() || ids.contains(&"_all") {
        return Ok(counts);
    }
    if let Some(missing) = ids.iter().find(|id| !counts.contains_key(**id)) {
        let reason = format!("WorkloadGroup with id {missing} does not exist");
        return Err(json!({"type": "resource_not_found_exception", "reason": reason}));
    }
    counts.retain(|id, _| ids.contains(&id.as_str()));
    Ok(counts)
}

/// The answer of `_wlm/stats`.
fn body(cluster_name: &str, answers: Answers) -> Value {
    let total = answers.len();
    let mut failures = Vec::new();
    let mut body = Map::new();
    for (id, counts) in answers {
        match counts {
            Ok(counts) => {
                body.insert(id, json!({"workload_groups": counts}));
            }
            Err(cause) => failures.push(json!({
                "type": "failed_node_exception",
                "reason": format!("Failed node [{id}]"),
                "node_id": id,
                "caused_by": cause,
            })),
        }
    }
    let failed = failures.len();
    let mut nodes = json!({"total": total, "successful": total - failed, "failed": failed});
    if failed > 0 {
        nodes["failures"] = failures.into();
    }
    body.insert("_nodes".to_owned(), nodes);
    body.insert("cluster_name".to_owned(), cluster_name.into());
    body.into()
}

async fn answer(
    state: &AppState,
    (uri, query): (&Uri, &[(String, String)]),
    which: (Option<&str>, Option<&str>),
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    Paging::read(query)?;
    let pretty = render::is_pretty(query)?;
    let answers = gather(state, which).await;
    Ok(render::json(
        &body(&state.node.cluster_name, answers),
        pretty,
    ))
}

/// Handles `GET /_wlm/stats`.
///
/// # Errors
///
/// 400 for a parameter that is unknown or cannot be.
#[utoipa::path(
    get,
    path = "/_wlm/stats",
    responses((status = 200, description = "By node and by workload group, how many searches ended, were refused, stopped and throttled, and what they use."))
)]
pub async fn all(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    answer(&state, (&uri, &query), (None, None)).await
}

/// Handles `GET /_wlm/stats/{workload_group_id}`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_wlm/stats/{workload_group_id}",
    params(("workload_group_id" = String, Path, description = "A comma list of the ids of groups, or `_all`.")),
    responses((status = 200, description = "What `GET /_wlm/stats` says of these groups."))
)]
pub async fn of_group(
    State(state): State<AppState>,
    Path(group): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    answer(&state, (&uri, &query), (None, Some(&group))).await
}

/// Handles `GET /_wlm/{node_id}/stats`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_wlm/{node_id}/stats",
    params(("node_id" = String, Path, description = "A comma list of nodes, as in `GET /_nodes/{node_id}`.")),
    responses((status = 200, description = "What `GET /_wlm/stats` says of these nodes."))
)]
pub async fn on_node(
    State(state): State<AppState>,
    Path(node): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    answer(&state, (&uri, &query), (Some(&node), None)).await
}

/// Handles `GET /_wlm/{node_id}/stats/{workload_group_id}`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_wlm/{node_id}/stats/{workload_group_id}",
    params(
        ("node_id" = String, Path, description = "A comma list of nodes, as in `GET /_nodes/{node_id}`."),
        ("workload_group_id" = String, Path, description = "A comma list of the ids of groups, or `_all`.")
    ),
    responses((status = 200, description = "What `GET /_wlm/stats` says of these groups on these nodes."))
)]
pub async fn of_group_on_node(
    State(state): State<AppState>,
    Path((node, group)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    answer(&state, (&uri, &query), (Some(&node), Some(&group))).await
}

#[cfg(test)]
mod tests;
