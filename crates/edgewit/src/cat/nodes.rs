//! `GET /_cat/nodes`: this node, or every live member of its cluster, with what each reports of its machine and of the
//! work of its shards (ADR 0465).
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-nodes/>

use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_cluster::Member;
use edgewit_core::engine::Engine;
use serde_json::Value;

use super::{cluster::host_of, columns::NODES, table::Cell};
use crate::{
    cluster::{
        Cluster,
        report::{self, Report},
    },
    node::Node,
    nodes_stats::system::now_millis,
    params,
};

/// Handles `GET /_cat/nodes`: this node, or every live member of its cluster.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a bad `format`, `v`, `h` or `?pretty`.
#[utoipa::path(
    get,
    path = "/_cat/nodes",
    responses((status = 200, description = "The nodes, one row each."))
)]
pub async fn nodes(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    if let Some(help) = NODES.check(&uri, &query, &["full_id", "local"])? {
        return Ok(help);
    }
    let full_id = params::boolean(&query, "full_id")?.unwrap_or(false);
    let cluster = cluster.as_deref();
    let manager = match cluster {
        Some(cluster) => cluster.manager().map(|member| member.id),
        None => Some(node.id.clone()),
    };
    let rows: Vec<Row> = report::gather(&engine, &node, cluster, None)
        .await
        .into_iter()
        .map(|(member, report)| Row {
            manager: manager.as_ref() == Some(&member.id),
            member,
            report,
        })
        .collect();
    NODES.answer(&query, &rows, |row, column| match column {
        "id" if full_id => Some(row.member.id.as_str().into()),
        _ => row.cell(column),
    })
}

/// A node, and its report when it gave one.
#[derive(Debug)]
struct Row {
    member: Member,
    manager: bool,
    report: Option<Report>,
}

impl Row {
    fn cell(&self, column: &str) -> Option<Cell> {
        let Self {
            member, manager, ..
        } = self;
        Some(match column {
            // Shortened, as OpenSearch does without `full_id`.
            "id" => member.id.chars().take(4).collect::<String>().into(),
            "ip" => host_of(&member.http).into(),
            "port" => member.transport.rsplit_once(':')?.1.into(),
            "http_address" => member.http.as_str().into(),
            "node.role" => crate::node::role_letters(&member.roles).into(),
            "node.roles" => member.roles.join(",").into(),
            "cluster_manager" => if *manager { "*" } else { "-" }.into(),
            "name" => member.name.as_str().into(),
            _ => return reported(self.report.as_ref()?, column),
        })
    }
}

/// What `report` has for `column`. The heap is the memory that the circuit breakers watch.
fn reported(report: &Report, column: &str) -> Option<Cell> {
    let stats = &report.stats;
    let heap = &stats["breakers"]["parent"];
    let (memory, files) = (&stats["os"]["mem"], &stats["process"]);
    let whole = |value: &Value| value.as_u64();
    let bytes = |value: &Value| value.as_u64().map(Cell::Bytes);
    let load = |minutes: &str| {
        let load = stats["os"]["cpu"]["load_average"][minutes].as_f64()?;
        Some(format!("{load:.2}").into())
    };
    let disk = || {
        let total = whole(&stats["fs"]["total"]["total_in_bytes"])?;
        let free = whole(&stats["fs"]["total"]["available_in_bytes"])?;
        Some((total, free, total.saturating_sub(free)))
    };
    let of_heap = (
        &heap["estimated_size_in_bytes"],
        &heap["limit_size_in_bytes"],
    );
    let of_files = (
        &files["open_file_descriptors"],
        &files["max_file_descriptors"],
    );
    match column {
        "pid" => report.pid.map(|pid| Cell::Number(pid.into())),
        "version" => Some(report.version.as_str().into()),
        "type" => Some("edgewit".into()),
        "build" => report.build.as_deref().map(Into::into),
        "disk.total" => Some(Cell::Bytes(disk()?.0)),
        "disk.avail" => Some(Cell::Bytes(disk()?.1)),
        "disk.used" => Some(Cell::Bytes(disk()?.2)),
        "disk.used_percent" => {
            let (total, _, used) = disk()?;
            // Hundredths of a percent, rounded.
            let part = (used.saturating_mul(10_000) + total / 2).checked_div(total);
            let part = part.unwrap_or(10_000);
            Some(format!("{}.{:02}", part / 100, part % 100).into())
        }
        "heap.current" => bytes(of_heap.0),
        "heap.max" => bytes(of_heap.1),
        "heap.percent" => percent(whole(of_heap.0)?, whole(of_heap.1)?),
        "ram.current" => bytes(&memory["used_in_bytes"]),
        "ram.max" => bytes(&memory["total_in_bytes"]),
        "ram.percent" => whole(&memory["used_percent"]).map(Cell::Number),
        "file_desc.current" => whole(of_files.0).map(Cell::Number),
        "file_desc.max" => whole(of_files.1).map(Cell::Number),
        "file_desc.percent" => percent(whole(of_files.0)?, whole(of_files.1)?),
        "cpu" => whole(&stats["os"]["cpu"]["percent"]).map(Cell::Number),
        "load_1m" => load("1m"),
        "load_5m" => load("5m"),
        "load_15m" => load("15m"),
        "uptime" => Some(Cell::Millis(now_millis().saturating_sub(report.started?))),
        "script.compilations" | "script.cache_evictions" | "script.compilation_limit_triggered" => {
            Some(Cell::Number(0))
        }
        _ => NODES.counted(column, &stats["indices"]),
    }
}

fn percent(part: u64, of: u64) -> Option<Cell> {
    (part.saturating_mul(100)).checked_div(of).map(Cell::Number)
}

#[cfg(test)]
mod tests;
