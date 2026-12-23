//! `GET /_cat/allocation[/{nodes}]`: how many shards and how much disk each data node has.
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-allocation/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_cluster::Member;
use edgewit_core::engine::Engine;

use super::{PARAMS, answer, bytes, cluster::host_of};
use crate::{
    cluster::{
        Cluster,
        report::{Report, gather, placed},
    },
    health::Health,
    node::Node,
    params,
};

const COLUMNS: [&str; 9] = [
    "shards",
    "disk.indices",
    "disk.used",
    "disk.avail",
    "disk.total",
    "disk.percent",
    "host",
    "ip",
    "node",
];

type Params = Query<Vec<(String, String)>>;
type States = (
    State<Arc<Engine>>,
    State<Arc<Node>>,
    State<Option<Arc<Cluster>>>,
);

/// Handles `GET /_cat/allocation`: a row for each data node, and one for the copies on no node.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or column.
#[utoipa::path(get, path = "/_cat/allocation", responses((status = 200, description = "Shards and disk per node.")))]
pub async fn allocation(
    states: States,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    rows(states, None, &uri, &query).await
}

/// Handles `GET /_cat/allocation/{nodes}`: the rows of some nodes.
///
/// # Errors
///
/// As [`allocation`].
#[utoipa::path(
    get,
    path = "/_cat/allocation/{nodes}",
    params(("nodes" = String, Path, description = "Node ids, names or patterns.")),
    responses((status = 200, description = "Shards and disk of the matching nodes."))
)]
pub async fn allocation_of(
    states: States,
    Path(nodes): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    rows(states, Some(&nodes), &uri, &query).await
}

/// A row: a node with how many shards it has, or the copies on no node.
enum Row<'a> {
    Node(&'a Member, usize, Option<&'a Report>),
    Unassigned(u64),
}

async fn rows(
    (State(engine), State(node), State(cluster)): States,
    nodes: Option<&str>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    const ALLOWED: [&str; 4] = [
        "bytes",
        "local",
        "cluster_manager_timeout",
        "master_timeout",
    ];
    params::check(uri, query, &[PARAMS, &ALLOWED].concat())?;
    let cluster = cluster.as_deref();
    let reports = gather(&engine, &node, cluster, nodes).await;
    let placed = placed(&node, cluster, &engine.catalog().list());
    let data = reports
        .iter()
        .filter(|(member, _)| member.roles.iter().any(|role| role == "data"));
    let mut rows: Vec<Row<'_>> = data
        .map(|(member, report)| {
            let shards = placed.iter().filter(|copy| copy.node == member.id).count();
            Row::Node(member, shards, report.as_ref())
        })
        .collect();
    let unassigned = Health::current(engine, cluster).await?.unassigned;
    if unassigned > 0 {
        rows.push(Row::Unassigned(unassigned));
    }
    let bytes = bytes(query);
    answer(query, "allocation", &COLUMNS, &rows, |row, column| {
        let (member, shards, report) = match row {
            Row::Node(member, shards, report) => (member, shards, report),
            Row::Unassigned(shards) => {
                return match column {
                    "shards" => Some(shards.to_string()),
                    "node" => Some("UNASSIGNED".to_owned()),
                    _ => None,
                };
            }
        };
        let disk = |name: &str| report.as_ref()?.stats["fs"]["total"][name].as_u64();
        let total = || disk("total_in_bytes");
        let used = || Some(total()?.saturating_sub(disk("available_in_bytes")?));
        Some(match column {
            "shards" => shards.to_string(),
            "disk.indices" => {
                let copies = &report.as_ref()?.copies;
                bytes(copies.iter().map(|copy| copy.figures.bytes).sum())
            }
            "disk.used" => bytes(used()?),
            "disk.avail" => bytes(disk("available_in_bytes")?),
            "disk.total" => bytes(total()?),
            "disk.percent" => (used()? * 100).checked_div(total()?)?.to_string(),
            "node" => member.name.clone(),
            _ => host_of(&member.http),
        })
    })
}
