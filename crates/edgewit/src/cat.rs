//! `GET /_cat/indices` and `GET /_cat/indices/{index}`: OpenSearch's index list, as JSON or as a text table
//! ([`table`]).
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-indices/>

pub mod allocation;
pub mod attributes;
pub mod cluster;
mod columns;
pub mod count;
pub mod node_info;
pub mod plugins;
pub mod routes;
pub mod segment_replication;
pub mod segments;
pub(crate) mod table;
pub mod templates;

use edgewit_core::settings::Level;
use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::Uri,
    response::{IntoResponse, Response},
};
use edgewit_cluster::state::ShardState;
use edgewit_core::{catalog::IndexMeta, date_render, engine::Engine};

use self::{columns::INDICES, table::Cell};
use crate::{
    cluster::{Cluster, shards::Figures},
    error::OpenSearchError,
    indices::blocking,
    params,
};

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
    if let Some(help) = INDICES.check(uri, query, &["bytes", params::EXPAND_WILDCARDS])? {
        return Ok(help);
    }
    let indices = match cluster {
        Some(cluster) => cluster_rows(&cluster, engine, &expr).await?,
        None => blocking(move || rows(&engine, &expr)).await?,
    };
    INDICES.answer(query, &indices, cell)
}

/// A count as a figure.
pub(crate) fn number(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

/// Epoch seconds and `HH:MM:SS` in UTC, as the `epoch` and `timestamp` columns show the time of the answer.
#[must_use]
pub(crate) fn epoch_and_time() -> (u64, String) {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    (seconds, time_of_day(seconds))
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

/// One cell. An index has its primaries assigned; it is yellow when it asks for replicas, which one node cannot
/// assign (ADR 0019). A closed index shows no counts or sizes.
fn cell(row: &Row, column: &str) -> Option<Cell> {
    let Row {
        meta, primaries, ..
    } = row;
    let closed = meta.closed;
    Some(match column {
        "health" => row
            .health
            .unwrap_or_else(|| crate::health::index_status(meta))
            .into(),
        "status" if closed => "close".into(),
        "status" => "open".into(),
        "index" => meta.name.as_str().into(),
        "uuid" => meta.uuid.as_str().into(),
        "pri" => Cell::Number(meta.settings.number_of_shards.into()),
        "rep" => Cell::Number(meta.settings.number_of_replicas.into()),
        "creation.date" => Cell::Number(meta.creation_date),
        "creation.date.string" => {
            let created = i64::try_from(meta.creation_date).unwrap_or(i64::MAX);
            date_render::render("strict_date_time", created).into()
        }
        _ if closed => return None,
        "docs.count" => Cell::Number(primaries.docs),
        "docs.deleted" => Cell::Number(primaries.deleted),
        "store.size" => Cell::Bytes(row.bytes),
        _ => Cell::Bytes(primaries.bytes),
    })
}

#[cfg(test)]
mod tests;
