//! `GET /_nodes[/{node_id}]/hot_threads`: the threads of a node that keep the processor busiest (ADR 0397). They are
//! those of the operating system, as `top -H` lists them. Unlike a Java virtual machine, Edgewit cannot say what a thread runs.
//! <https://docs.opensearch.org/3.10/api-reference/nodes-apis/nodes-hot-threads/>

mod threads;

use std::{fmt::Write as _, sync::Arc, time::Duration};

use axum::{
    extract::{Path, Query, State},
    http::{Uri, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    date_render,
    units::{self, nanos_text},
};

use crate::{error::OpenSearchError, node::Node, nodes_stats::system::now_millis, params};
use threads::Thread;

const PARAMS: &[&str] = &[
    "threads",
    "interval",
    "snapshots",
    "type",
    "ignore_idle_threads",
    "timeout",
];

/// The most `snapshots` that OpenSearch takes stacks of, where its setting says nothing else.
const MOST_SNAPSHOTS: i32 = 500;

/// What a request asks.
#[derive(Debug, PartialEq, Eq)]
struct Asked {
    threads: i32,
    interval: Duration,
    ignores_idle: bool,
    /// Whether OpenSearch knows the `type`: its nodes fail for another, and an answer leaves them out.
    is_known: bool,
}

impl Asked {
    fn read(query: &[(String, String)]) -> Result<Self, OpenSearchError> {
        let kind = params::last(query, "type").unwrap_or("cpu");
        let interval = params::last(query, "interval").unwrap_or("500ms");
        let interval = units::time_value("interval", interval)?;
        let asked = Self {
            threads: params::int(query, "threads")?.unwrap_or(3),
            interval: interval.unwrap_or_default(),
            ignores_idle: params::boolean(query, "ignore_idle_threads")?.unwrap_or(true),
            is_known: matches!(kind, "cpu" | "wait" | "block"),
        };
        let snapshots = params::int(query, "snapshots")?.unwrap_or(10);
        if !(1..=MOST_SNAPSHOTS).contains(&snapshots) {
            return Err(OpenSearchError::illegal_argument(format!(
                "[{snapshots}] is not a valid value for [snapshots], it must be between 1 and [{MOST_SNAPSHOTS}] \
                 (configurable via [monitor.jvm.hot_threads.max_snapshots])"
            )));
        }
        if asked.is_known && kind != "cpu" {
            return Err(OpenSearchError::illegal_argument(format!(
                "Edgewit supports only [type=cpu] for hot threads, got [{kind}]"
            )));
        }
        super::timeout(query, "NodesHotThreadsRequest")?;
        Ok(asked)
    }
}

/// Handles `GET /_nodes/hot_threads`.
///
/// # Errors
///
/// A 400 for an unrecognized or bad parameter, and for the `type` `wait` or `block`.
#[utoipa::path(
    get,
    path = "/_nodes/hot_threads",
    responses((status = 200, description = "The busiest threads of every node, as text."))
)]
pub async fn all(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&node, "_all", &uri, &query).await
}

/// Handles `GET /_nodes/{node_id}/hot_threads`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_nodes/{node_id}/hot_threads",
    params(("node_id" = String, Path, description = "Node ids, names or patterns.")),
    responses((status = 200, description = "The busiest threads of the matching nodes, as text."))
)]
pub async fn of_nodes(
    State(node): State<Arc<Node>>,
    Path(nodes): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&node, &nodes, &uri, &query).await
}

/// Handles `GET /_cluster/nodes/hot_threads`, an older path of [`all`].
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_cluster/nodes/hot_threads",
    responses((status = 200, description = "The busiest threads of every node, as text."))
)]
pub async fn of_cluster(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&node, "_all", &uri, &query).await
}

/// Handles `GET /_cluster/nodes/{node_id}/hot_threads`, an older path of [`of_nodes`].
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_cluster/nodes/{node_id}/hot_threads",
    params(("node_id" = String, Path, description = "Node ids, names or patterns.")),
    responses((status = 200, description = "The busiest threads of the matching nodes, as text."))
)]
pub async fn of_cluster_nodes(
    State(node): State<Arc<Node>>,
    Path(nodes): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&node, &nodes, &uri, &query).await
}

async fn answer(
    node: &Node,
    nodes: &str,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, &[PARAMS, &["format"]].concat())?;
    let asked = Asked::read(query)?;
    let text = if asked.is_known && asked.threads >= 0 && super::selects(node, nodes) {
        let at = now_millis();
        let before = threads::list();
        tokio::time::sleep(asked.interval).await;
        let busiest = threads::busiest(&before, &threads::list(), &asked);
        format!("::: {}\n{}\n", described(node), shown(&asked, at, &busiest))
    } else {
        String::new()
    };
    Ok(([(CONTENT_TYPE, "text/plain; charset=UTF-8")], text).into_response())
}

/// `node` as OpenSearch writes one: its name, ids, addresses, roles and attributes.
fn described(node: &Node) -> String {
    let address = node.publish_address();
    let mut text = format!(
        "{{{}}}{{{id}}}{{{id}}}{{{}}}{{{address}}}{{{}}}",
        node.name,
        address.ip(),
        node.role_letters(),
        id = node.id,
    );
    if !node.attributes.is_empty() {
        let attributes = node.attributes.iter();
        let attributes: Vec<String> = attributes
            .map(|(name, of)| format!("{name}={of}"))
            .collect();
        let _ = write!(text, "{{{}}}", attributes.join(", "));
    }
    text
}

/// `busiest` as OpenSearch writes them, each line three spaces in.
fn shown(asked: &Asked, at: u64, busiest: &[Thread]) -> String {
    let nanos = |time: Duration| nanos_text(u64::try_from(time.as_nanos()).unwrap_or(u64::MAX));
    let interval = if asked.interval.is_zero() {
        "0s".to_owned()
    } else {
        nanos(asked.interval)
    };
    let at = date_render::render("strict_date_time", i64::try_from(at).unwrap_or(i64::MAX));
    let mut text = format!(
        "   Hot threads at {at}, interval={interval}, busiestThreads={}, ignoreIdleThreads={}:\n",
        asked.threads, asked.ignores_idle
    );
    for thread in busiest {
        let part = if asked.interval.is_zero() {
            0.0
        } else {
            thread.busy.as_secs_f64() / asked.interval.as_secs_f64() * 100.0
        };
        let _ = write!(
            text,
            "   \n   {part:4.1}% ({} out of {interval}) cpu usage by thread '{}[{}]'\n",
            nanos(thread.busy),
            thread.name,
            thread.id
        );
    }
    text
}

#[cfg(test)]
mod tests;
