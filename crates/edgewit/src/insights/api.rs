//! `GET /_insights/top_queries`.
//! <https://docs.opensearch.org/3.10/observing-your-data/query-insights/top-n-queries/>

use std::cmp::Reverse;

use axum::{
    Extension,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{error::IndexError, java_time::zoned, units};
use serde_json::{Value, json};

use super::{between, history::read as history, record::Metric, viewer::Viewer};
use crate::{error::OpenSearchError, params, render, security::Caller, state::AppState};

type Params = Query<Vec<(String, String)>>;

const PARAMS: &[&str] = &[
    "type",
    "from",
    "to",
    "id",
    "verbose",
    "recommendations",
    "timeout",
];

/// Which searches are asked for, and how much of them.
#[derive(Debug, PartialEq, Eq)]
struct Filter {
    metric: Metric,
    /// The first and the last epoch milliseconds.
    times: Option<(i64, i64)>,
    id: Option<String>,
    is_whole: bool,
    has_recommendations: bool,
}

impl Filter {
    /// Reads the parameters `query` of a request to `path`.
    fn read(path: &str, query: &[(String, String)]) -> Result<Self, OpenSearchError> {
        let refused = |reason: String| {
            let reason = format!("request [{path}] {reason}");
            OpenSearchError::from(IndexError::illegal_argument(reason))
        };
        let last = |name| params::last(query, name);
        let is_whole = params::boolean(query, "verbose")?.unwrap_or(true);
        let has_recommendations = params::boolean(query, "recommendations")?.unwrap_or(false);
        let name = last("type").unwrap_or("latency");
        let metric = Metric::named(name)
            .ok_or_else(|| refused(format!("contains invalid metric type [{name}]")))?;
        let time = |name: &str, text: &str| {
            zoned(text).ok_or_else(|| {
                refused(format!(
                    "contains invalid '{name}' date format. Expected ISO8601 format string \
                     (YYYY-MM-DD'T'HH:mm:ss.SSSZ): [{text}]"
                ))
            })
        };
        let times = match (last("from"), last("to")) {
            (None, None) => None,
            (Some(from), Some(to)) => {
                let (first, end) = (time("from", from)?, time("to", to)?);
                if first > end {
                    return Err(refused(format!(
                        "contains invalid time range. 'from' date [{from}] must be before 'to' date [{to}]"
                    )));
                }
                Some((first, end))
            }
            _ => {
                let reason = "is missing one of the time parameters. Both must be provided";
                return Err(refused(reason.to_owned()));
            }
        };
        if let Some(timeout) = last("timeout") {
            units::time_value("TopQueriesRequest.timeout", timeout)?;
        }
        Ok(Self {
            metric,
            times,
            id: last("id").map(str::to_owned),
            is_whole,
            has_recommendations,
        })
    }
}

/// Handles `GET /_insights/top_queries`: the searches that took longest, or used most, in the last two windows.
///
/// # Errors
///
/// 400 for a parameter that cannot be.
#[utoipa::path(
    get,
    path = "/_insights/top_queries",
    params(
        ("type" = Option<String>, Query, description = "`latency` (the default), `cpu` or `memory`."),
        ("from" = Option<String>, Query, description = "Only searches that started at this time or later, also those kept in indices. Needs `to`."),
        ("to" = Option<String>, Query, description = "Only searches that started at this time or before."),
        ("id" = Option<String>, Query, description = "Only the search with this id."),
        ("verbose" = Option<bool>, Query, description = "`false` leaves out the source and what each part cost.")
    ),
    responses(
        (status = 200, description = "`top_queries`: the highest first."),
        (status = 400, description = "A parameter that cannot be.")
    )
)]
pub async fn all(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    shown(&state, caller.as_deref(), None, (&uri, &query)).await
}

/// Handles `GET /_insights/top_queries/{node_id}`: those that the nodes were asked for.
///
/// # Errors
///
/// As without nodes.
#[utoipa::path(
    get,
    path = "/_insights/top_queries/{node_id}",
    params(("node_id" = String, Path, description = "Node ids, names or filters, comma-separated.")),
    responses((status = 200, description = "`top_queries`: the highest first."))
)]
pub async fn on_node(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(nodes): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    shown(&state, caller.as_deref(), Some(&nodes), (&uri, &query)).await
}

async fn shown(
    state: &AppState,
    caller: Option<&Caller>,
    nodes: Option<&str>,
    (uri, query): (&Uri, &[(String, String)]),
) -> Result<Response, Response> {
    let filter = Filter::read(uri.path(), query)?;
    params::check(uri, query, PARAMS)?;
    let mut records = between::gather(state, nodes, filter.metric).await;
    let viewer = Viewer::new(&state.node.settings, caller);
    records.retain(|record| {
        let at = i64::try_from(record.at).unwrap_or(i64::MAX);
        viewer.sees(Some(record.who()))
            && filter.id.as_ref().is_none_or(|id| *id == record.id)
            && filter
                .times
                .is_none_or(|(first, end)| (first..=end).contains(&at))
    });
    records.sort_by_key(|record| Reverse(record.value(filter.metric)));
    let mut shown: Vec<Value> = records
        .iter()
        .map(|record| record.shown(filter.is_whole))
        .collect();
    if let Some(times) = filter.times {
        let id = (filter.id.as_deref(), filter.is_whole);
        let before = history::top(&state.node, &viewer, filter.metric, times, id).await;
        let is_new = |one: &Value| !records.iter().any(|record| one["id"] == record.id);
        shown.extend(before.into_iter().filter(is_new));
        shown.sort_by_key(|one| Reverse(history::value(one, filter.metric)));
    }
    if filter.has_recommendations {
        // OpenSearch 3.10 has the parameter and no rule that recommends anything.
        for one in &mut shown {
            one["recommendations"] = json!([]);
        }
    }
    let answer = json!({"top_queries": shown});
    Ok(render::json(&answer, render::is_pretty(query)?))
}

#[cfg(test)]
mod tests;
