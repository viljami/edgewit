//! `GET /_cat/indices` and `GET /_cat/indices/{index}`: OpenSearch's index list, as JSON or as a text table, and the
//! table rendering the other `_cat` APIs share ([`answer`]).
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-indices/>

pub mod allocation;
pub mod attributes;
pub mod cluster;
pub mod count;
pub mod node_info;
pub mod plugins;
pub mod routes;
pub mod segment_replication;
pub mod segments;
pub mod templates;

use edgewit_core::settings::Level;
use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{Uri, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use edgewit_cluster::state::ShardState;
use edgewit_core::{catalog::IndexMeta, engine::Engine, units::bytes_text};
use serde_json::{Map, Value};

use crate::{
    cluster::{Cluster, shards::Figures},
    error::OpenSearchError,
    indices::blocking,
    params, render,
};

/// The parameters every `_cat` API takes besides the global ones.
pub(crate) const PARAMS: &[&str] = &["format", "v", "h"];

/// Every column, in OpenSearch's order.
const COLUMNS: [&str; 10] = [
    "health",
    "status",
    "index",
    "uuid",
    "pri",
    "rep",
    "docs.count",
    "docs.deleted",
    "store.size",
    "pri.store.size",
];

/// Handles `GET /_cat/indices`: every index.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a bad `format`, `v`, `h` or `?pretty`.
#[utoipa::path(
    get,
    path = "/_cat/indices",
    responses((status = 200, description = "Every index, as a text table or a JSON array (`?format=json`)."))
)]
pub async fn all(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    indices(engine, cluster, "_all".to_owned(), &uri, &query).await
}

/// Handles `GET /_cat/indices/{index}`: the indices a multi-target expression resolves to.
///
/// # Errors
///
/// As [`all`], and a 404 when a concrete name does not exist.
#[utoipa::path(
    get,
    path = "/_cat/indices/{index}",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses(
        (status = 200, description = "The indices, as a text table or a JSON array (`?format=json`)."),
        (status = 404, description = "A concrete name does not exist."),
    )
)]
pub async fn some(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    indices(engine, cluster, index, &uri, &query).await
}

/// How the answer is rendered.
enum Format {
    Text { header: bool },
    Json { pretty: bool },
}

/// An index, what its last refresh made searchable (in its primaries, and the bytes of all copies), and its health
/// when a cluster gives it.
struct Row {
    meta: IndexMeta,
    primaries: Figures,
    bytes: u64,
    health: Option<&'static str>,
}

async fn indices(
    engine: Arc<Engine>,
    cluster: Option<Arc<Cluster>>,
    expr: String,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(
        uri,
        query,
        &[PARAMS, &["bytes", params::EXPAND_WILDCARDS]].concat(),
    )?;
    let indices = match cluster {
        Some(cluster) => cluster_rows(&cluster, engine, &expr).await?,
        None => blocking(move || rows(&engine, &expr)).await?,
    };
    let bytes = bytes(query);
    answer(query, "indices", &COLUMNS, &indices, |row, column| {
        cell(row, column, &bytes)
    })
}

/// A `_cat` answer: `rows` in the columns `h` selects from `all` (every one without `h`), as a text table or as JSON
/// with `format=json`. `cell` gives a row's value in a column.
pub(crate) fn answer<R>(
    query: &[(String, String)],
    api: &str,
    all: &[&'static str],
    rows: &[R],
    cell: impl Fn(&R, &str) -> Option<String>,
) -> Result<Response, Response> {
    answer_of(query, api, (all, all), rows, cell)
}

/// As [`answer`], with only the columns `shown` without `h`.
pub(crate) fn answer_of<R>(
    query: &[(String, String)],
    api: &str,
    (shown, all): (&[&'static str], &[&'static str]),
    rows: &[R],
    cell: impl Fn(&R, &str) -> Option<String>,
) -> Result<Response, Response> {
    let format = format(query)?;
    let columns = match params::last(query, "h") {
        None => shown.to_vec(),
        selected => select(all, selected, api)?,
    };
    let rows: Vec<Vec<Option<String>>> = rows
        .iter()
        .map(|row| columns.iter().map(|column| cell(row, column)).collect())
        .collect();
    Ok(match format {
        Format::Json { pretty } => render::json(&json_rows(&columns, &rows), pretty),
        Format::Text { header } => {
            let rows: Vec<Vec<String>> = rows
                .into_iter()
                .map(|row| row.into_iter().map(Option::unwrap_or_default).collect())
                .collect();
            text(&columns, &rows, header)
        }
    })
}

/// How `bytes` of a request shows a size: in whole units of the one it names, or as `4.5kb` without a known one.
pub(crate) fn bytes(query: &[(String, String)]) -> impl Fn(u64) -> String + use<> {
    let shift = match params::last(query, "bytes") {
        Some("b") => Some(0),
        Some("k" | "kb") => Some(10),
        Some("m" | "mb") => Some(20),
        Some("g" | "gb") => Some(30),
        Some("t" | "tb") => Some(40),
        Some("p" | "pb") => Some(50),
        _ => None,
    };
    move |bytes| shift.map_or_else(|| bytes_text(bytes), |shift| (bytes >> shift).to_string())
}

/// How `time` of a request shows milliseconds: in whole units of the one it names, or as `1.5s` without a known one.
pub(crate) fn times(query: &[(String, String)]) -> impl Fn(u64) -> String + use<> {
    let unit = params::last(query, "time").map(str::to_owned);
    move |ms| match unit.as_deref() {
        Some("d") => (ms / 86_400_000).to_string(),
        Some("h") => (ms / 3_600_000).to_string(),
        Some("m") => (ms / 60_000).to_string(),
        Some("s") => (ms / 1000).to_string(),
        Some("ms") => ms.to_string(),
        Some("micros") => ms.saturating_mul(1000).to_string(),
        Some("nanos") => ms.saturating_mul(1_000_000).to_string(),
        _ => node_info::duration_text(ms),
    }
}

/// Epoch seconds and `HH:MM:SS` in UTC, as the `epoch` and `timestamp` columns show the time of the answer.
#[must_use]
pub(crate) fn epoch_and_time() -> (String, String) {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    (seconds.to_string(), time_of_day(seconds))
}

/// `HH:MM:SS` in UTC of an epoch second.
#[must_use]
pub(crate) fn time_of_day(seconds: u64) -> String {
    let of_day = seconds % 86_400;
    format!(
        "{:02}:{:02}:{:02}",
        of_day / 3600,
        of_day % 3600 / 60,
        of_day % 60
    )
}

/// The indices of a cluster that `expr` resolves to, with the documents their started shards report; red while a
/// primary is unassigned.
async fn cluster_rows(
    cluster: &Cluster,
    engine: Arc<Engine>,
    expr: &str,
) -> Result<Vec<Row>, Response> {
    let catalog = engine.catalog();
    let metas: Vec<IndexMeta> = catalog
        .resolve_for(expr, Level::MetadataRead)
        .map_err(|err| OpenSearchError::from(err).into_response())?
        .iter()
        .filter_map(|name| catalog.get(name))
        .collect();
    let reported = crate::cluster::shards::gather(cluster, engine).await?;
    let state = cluster.state();
    Ok(metas
        .into_iter()
        .map(|meta| {
            let shards = 0..meta.settings.number_of_shards;
            let copies = |replicas: bool| {
                shards
                    .clone()
                    .filter_map(|number| Some((number, state.copies(&meta.uuid, number)?)))
                    .flat_map(move |(number, copies)| {
                        let replicas = copies.replicas.iter().filter(move |_| replicas);
                        let nodes = copies.primary.iter().chain(replicas);
                        nodes.map(move |node| (number, node.clone()))
                    })
                    .filter_map(|(number, node)| reported.get(&(meta.uuid.clone(), number, node)))
                    .copied()
                    .sum::<Figures>()
            };
            let (primaries, bytes) = (copies(false), copies(true).bytes);
            let red = shards
                .clone()
                .any(|number| !matches!(state.shard(&meta.uuid, number), ShardState::Started(_)));
            let yellow = shards.into_iter().any(|number| {
                let replicas = state.replicas(&meta.uuid, number);
                replicas.len() < usize::try_from(meta.settings.number_of_replicas).unwrap_or(0)
                    || replicas
                        .iter()
                        .any(|copy| !matches!(copy, ShardState::Started(_)))
            });
            Row {
                health: Some(if red {
                    "red"
                } else if yellow {
                    "yellow"
                } else {
                    "green"
                }),
                primaries,
                bytes,
                meta,
            }
        })
        .collect())
}

/// The indices `expr` resolves to, with their searchable document counts. While recovery replays the shards, the
/// catalog alone answers and every count is zero. A closed index has no counts.
fn rows(engine: &Engine, expr: &str) -> Result<Vec<Row>, edgewit_core::error::IndexError> {
    let catalog = engine.catalog();
    let names = catalog.resolve_for(expr, Level::MetadataRead)?;
    let metas: Vec<_> = names.iter().filter_map(|name| catalog.get(name)).collect();
    let recovered = engine.is_recovered();
    if recovered {
        engine.open_together(&metas, |uuid, number| engine.is_local(uuid, number));
    }
    let rows = metas
        .into_iter()
        .filter_map(|meta| row(engine, meta, recovered).transpose());
    rows.collect()
}

/// The row of `meta`; `None` when the index was deleted since it was listed.
fn row(
    engine: &Engine,
    meta: IndexMeta,
    recovered: bool,
) -> Result<Option<Row>, edgewit_core::error::IndexError> {
    let figures = if meta.closed || !recovered {
        Ok(Figures::default())
    } else {
        let shards = engine.written(&meta);
        shards.map(|shards| shards.iter().map(|(_, shard)| Figures::of(shard)).sum())
    };
    let (meta, figures) = match figures {
        Ok(figures) => (meta, figures),
        Err(error) => match engine.catalog().get(&meta.name) {
            Some(now) if now.uuid == meta.uuid && !now.closed => return Err(error),
            Some(now) if now.uuid == meta.uuid => (now, Figures::default()),
            _ => return Ok(None),
        },
    };
    Ok(Some(Row {
        meta,
        primaries: figures,
        bytes: figures.bytes,
        health: None,
    }))
}

fn format(query: &[(String, String)]) -> Result<Format, Response> {
    let pretty = render::is_pretty(query)?;
    // OpenSearch reads the format case-insensitively.
    let format = params::last(query, "format").map(str::to_ascii_lowercase);
    match format.as_deref() {
        None | Some("text") => Ok(Format::Text {
            header: params::boolean(query, "v")?.unwrap_or(false),
        }),
        Some("json") => Ok(Format::Json { pretty }),
        Some(other) => Err(OpenSearchError::illegal_argument(format!(
            "Edgewit supports format [text] and [json] for _cat APIs, got [{other}]"
        ))
        .into()),
    }
}

/// The `_cat/indices` columns `h` selects, in its order; all of them without `h`.
#[cfg(test)]
fn columns(selected: Option<&str>) -> Result<Vec<&'static str>, OpenSearchError> {
    select(&COLUMNS, selected, "indices")
}

/// The columns of `all` that `h` selects, in its order; all of them without `h`.
fn select(
    all: &[&'static str],
    selected: Option<&str>,
    api: &str,
) -> Result<Vec<&'static str>, OpenSearchError> {
    let Some(selected) = selected else {
        return Ok(all.to_vec());
    };
    selected
        .split(',')
        .map(|name| {
            all.iter()
                .find(|column| **column == name)
                .copied()
                .ok_or_else(|| {
                    OpenSearchError::illegal_argument(format!(
                        "Edgewit does not support _cat/{api} column [{name}]"
                    ))
                })
        })
        .collect()
}

/// One cell. An index has its primaries assigned; it is yellow when it asks for replicas, which one node cannot
/// assign (ADR 0019). A closed index shows no counts or sizes.
fn cell(row: &Row, column: &str, bytes: impl Fn(u64) -> String) -> Option<String> {
    let Row {
        meta, primaries, ..
    } = row;
    let closed = meta.closed;
    Some(match column {
        "health" => row
            .health
            .unwrap_or_else(|| crate::health::index_status(meta))
            .to_owned(),
        "status" if closed => "close".to_owned(),
        "status" => "open".to_owned(),
        "index" => meta.name.clone(),
        "uuid" => meta.uuid.clone(),
        "pri" => meta.settings.number_of_shards.to_string(),
        "rep" => meta.settings.number_of_replicas.to_string(),
        _ if closed => return None,
        "docs.count" => primaries.docs.to_string(),
        "docs.deleted" => primaries.deleted.to_string(),
        "store.size" => bytes(row.bytes),
        _ => bytes(primaries.bytes),
    })
}

fn json_rows(columns: &[&str], rows: &[Vec<Option<String>>]) -> Value {
    rows.iter()
        .map(|row| {
            let object: Map<String, Value> = columns
                .iter()
                .zip(row)
                .map(|(column, value)| {
                    let value = value.as_deref().map_or(Value::Null, Value::from);
                    ((*column).to_owned(), value)
                })
                .collect();
            Value::Object(object)
        })
        .collect()
}

/// OpenSearch's text table: columns padded to their widest cell and joined by one space, one line per row, and a
/// header line first with `v`.
fn text(columns: &[&str], rows: &[Vec<String>], header: bool) -> Response {
    let head: Vec<String> = columns.iter().map(|column| (*column).to_owned()).collect();
    let lines: Vec<&Vec<String>> = header.then_some(&head).into_iter().chain(rows).collect();
    let widths: Vec<usize> = (0..columns.len())
        .map(|at| lines.iter().map(|line| line[at].len()).max().unwrap_or(0))
        .collect();
    let mut body = String::new();
    for line in lines {
        let cells: Vec<String> = line
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        body.push_str(cells.join(" ").trim_end());
        body.push('\n');
    }
    ([(CONTENT_TYPE, "text/plain; charset=UTF-8")], body).into_response()
}

#[cfg(test)]
mod tests;
