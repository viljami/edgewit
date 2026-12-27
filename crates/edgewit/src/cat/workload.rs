//! `GET /_list/wlm_stats`: what the nodes counted of each workload group (ADR 0410), as a table in pages.
//! <https://docs.opensearch.org/3.10/api-reference/list/index/>

use axum::{
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_core::aggs::render::java_double;
use edgewit_objectstore::s3::sign::sha256_hex;
use serde_json::json;

use super::table::{Cell, Column, Next, Table};
use crate::{
    params, render,
    state::AppState,
    workload::{
        stats::{self, PARAMS, Paging},
        tally::Counts,
    },
};

type Params = Query<Vec<(String, String)>>;

/// The line between two columns, which is a column itself.
const LINE: Column = Column::left("|", "", "");

const TABLE: Table = Table {
    api: "wlm_stats",
    columns: &[
        Column::left("NODE_ID", "", ""),
        LINE,
        Column::left("WORKLOAD_GROUP_ID", "", ""),
        LINE,
        Column::left("TOTAL_COMPLETIONS", "", ""),
        LINE,
        Column::left("TOTAL_REJECTIONS", "", ""),
        LINE,
        Column::left("TOTAL_CANCELLATIONS", "", ""),
        LINE,
        Column::left("TOTAL_THROTTLED", "", ""),
        LINE,
        Column::left("TOTAL_WOULD_THROTTLE", "", ""),
        LINE,
        Column::left("CPU_USAGE", "", ""),
        LINE,
        Column::left("MEMORY_USAGE", "", ""),
    ],
};

/// What a node counted of a group.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    node: String,
    group: String,
    counts: Counts,
}

fn cell(row: Option<&Row>, is_empty: bool, column: &str) -> Cell {
    let Some(Row {
        node,
        group,
        counts,
    }) = row
    else {
        // The line below the last page.
        return match column {
            "NODE_ID" => "No more pages available",
            // As OpenSearch finds a cell by the name of its column, it shows that of the first row.
            "|" if !is_empty => "|",
            _ => "-",
        }
        .into();
    };
    match column {
        "NODE_ID" => node.as_str().into(),
        "WORKLOAD_GROUP_ID" => group.as_str().into(),
        "TOTAL_COMPLETIONS" => Cell::Number(counts.total_completions),
        "TOTAL_REJECTIONS" => Cell::Number(counts.total_rejections),
        "TOTAL_CANCELLATIONS" => Cell::Number(counts.total_cancellations),
        "TOTAL_THROTTLED" => Cell::Number(counts.total_throttled),
        "TOTAL_WOULD_THROTTLE" => Cell::Number(counts.total_would_throttle),
        "CPU_USAGE" => java_double(counts.cpu.current_usage).into(),
        "MEMORY_USAGE" => java_double(counts.memory.current_usage).into(),
        _ => "|".into(),
    }
}

/// Why there is no page after the one that a token names.
const TAINTED: &str = "Parameter [next_token] has been tainted and is incorrect. Please provide a valid [next_token].";

/// The node and the group in `token`: the last ones of the page before.
fn last_of(token: &str) -> Result<(String, String), String> {
    let bytes = STANDARD.decode(token).map_err(|_| TAINTED)?;
    let text = String::from_utf8(bytes).map_err(|_| TAINTED)?;
    let parts: Vec<&str> = text.split('|').collect();
    match parts.as_slice() {
        [node, group, _, _, _, _] if parts.iter().all(|part| !part.trim().is_empty()) => {
            Ok(((*node).to_owned(), (*group).to_owned()))
        }
        _ => Err("Invalid pagination token format".to_owned()),
    }
}

/// The page of `rows` after the one that `token` ends, and the token of the next one.
fn page(
    mut rows: Vec<Row>,
    paging: Paging,
    token: Option<&str>,
) -> Result<(Vec<Row>, Option<String>), String> {
    let last = token.map(|token| last_of(token).map(|last| (token, last)));
    let last = last.transpose()?;
    rows.sort_by(|one, other| {
        let order = if paging.by_group {
            (&one.group, &one.node).cmp(&(&other.group, &other.node))
        } else {
            (&one.node, &one.group).cmp(&(&other.node, &other.group))
        };
        if paging.descending {
            order.reverse()
        } else {
            order
        }
    });
    let mut names: Vec<String> = rows
        .iter()
        .map(|row| format!("{}|{}", row.node, row.group))
        .collect();
    let start = match last {
        Some((token, (node, group))) => {
            let last = format!("{node}|{group}");
            let found = names.iter().position(|name| *name == last);
            found.ok_or_else(|| format!("Invalid or outdated token: {token}"))? + 1
        }
        None => 0,
    };
    let count = rows.len();
    let end = (start + paging.size).min(count);
    let next = (end < count).then(|| {
        let last = names[end - 1].clone();
        names.sort_unstable();
        let hash = sha256_hex(names.join(",").as_bytes());
        let order = if paging.descending { "DESC" } else { "ASC" };
        let sort = if paging.by_group {
            "WORKLOAD_GROUP"
        } else {
            "NODE_ID"
        };
        STANDARD.encode(format!("{last}|{count}|{hash}|{order}|{sort}"))
    });
    Ok((rows.drain(start..end).collect(), next))
}

async fn answer(
    state: &AppState,
    (uri, query): (&Uri, &[(String, String)]),
    which: (Option<&str>, Option<&str>),
) -> Result<Response, Response> {
    params::check(uri, query, &[PARAMS, &["v", "format"]].concat())?;
    let paging = Paging::read(query)?;
    let mut rows = Vec::new();
    for (node, counts) in stats::gather(state, which).await {
        for (group, counts) in counts.into_iter().flatten() {
            rows.push(Row {
                node: node.clone(),
                group,
                counts,
            });
        }
    }
    let token = params::last(query, "next_token").filter(|token| !token.is_empty());
    let (rows, next) = match page(rows, paging, token) {
        Ok(page) => page,
        Err(details) => {
            let body = json!({
                "error": "Pagination state has changed (e.g., new workload groups added or removed). Please restart \
                          pagination from the beginning by omitting the 'next_token' parameter.",
                "details": details,
            });
            let refused = render::json(&body, render::is_pretty(query)?);
            return Err((StatusCode::BAD_REQUEST, refused).into_response());
        }
    };
    let is_empty = rows.is_empty();
    let footer = next.is_none().then_some(None);
    let rows: Vec<Option<Row>> = rows.into_iter().map(Some).chain(footer).collect();
    let next = next.map(|token| Next(Some(token)));
    let cell = |row: &Option<Row>, column: &str| Some(cell(row.as_ref(), is_empty, column));
    TABLE.page(query, &rows, cell, next.as_ref())
}

/// Handles `GET /_list/wlm_stats`.
///
/// # Errors
///
/// 400 for a parameter that is unknown or cannot be, and for a token whose group is gone.
#[utoipa::path(
    get,
    path = "/_list/wlm_stats",
    responses((status = 200, description = "A page of what each node counted of each workload group."))
)]
pub async fn all(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    answer(&state, (&uri, &query), (None, None)).await
}

/// Handles `GET /_list/wlm_stats/stats/{workload_group_id}`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_list/wlm_stats/stats/{workload_group_id}",
    params(("workload_group_id" = String, Path, description = "A comma list of the ids of groups, or `_all`.")),
    responses((status = 200, description = "A page of what each node counted of these groups."))
)]
pub async fn of_group(
    State(state): State<AppState>,
    Path(group): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    answer(&state, (&uri, &query), (None, Some(&group))).await
}

/// Handles `GET /_list/wlm_stats/{node_id}/stats`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_list/wlm_stats/{node_id}/stats",
    params(("node_id" = String, Path, description = "A comma list of nodes, as in `GET /_nodes/{node_id}`.")),
    responses((status = 200, description = "A page of what these nodes counted of each group."))
)]
pub async fn on_node(
    State(state): State<AppState>,
    Path(node): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    answer(&state, (&uri, &query), (Some(&node), None)).await
}

/// Handles `GET /_list/wlm_stats/{node_id}/stats/{workload_group_id}`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_list/wlm_stats/{node_id}/stats/{workload_group_id}",
    params(
        ("node_id" = String, Path, description = "A comma list of nodes, as in `GET /_nodes/{node_id}`."),
        ("workload_group_id" = String, Path, description = "A comma list of the ids of groups, or `_all`.")
    ),
    responses((status = 200, description = "A page of what these nodes counted of these groups."))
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
