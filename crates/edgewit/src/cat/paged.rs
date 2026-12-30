//! `GET /_list`: `_cat/indices` and `_cat/shards` in pages, for clusters with thousands of indices (ADR 0397). An answer
//! counts the documents of the indices on its page only.
//! <https://docs.opensearch.org/3.10/api-reference/list/index/>

pub(crate) mod page;

use std::{collections::HashMap, sync::Arc};

use axum::{
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_core::{
    catalog::{IndexMeta, States, with_hidden},
    engine::Engine,
    settings::Level,
};

use self::page::{Of, Page};
use super::{
    cell,
    cluster::{ShardCopy, closed_copies, copies_of, shard_cell},
    columns::{INDICES, SHARDS},
    limits::Table,
    rows_of,
    table::plain,
};
use crate::{
    cluster::Cluster,
    error::OpenSearchError,
    index_options::{self, Closed},
    node::Node,
    params, render,
};

const PAGE: &[&str] = &["next_token", "size", "sort"];

/// How often a page is cut when one of its indices goes, or is closed, before its rows are read.
const ATTEMPTS: u32 = 5;

/// Whether an index of the page may have changed since the page was cut.
fn is_outdated(answer: &Result<Response, Response>) -> bool {
    let refused = answer.as_ref().err().map(Response::status);
    refused.is_some_and(|status| [StatusCode::NOT_FOUND, StatusCode::BAD_REQUEST].contains(&status))
}

/// Handles `GET /_list`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_list",
    responses((status = 200, description = "The paths of the `_list` APIs, one on each line."))
)]
pub async fn list(
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["format"])?;
    render::is_pretty(&query)?;
    // The face has U+2011 for a mouth, as OpenSearch writes it.
    Ok(plain(
        ":\u{2011}|\n/_list/indices\n/_list/indices/{index}\n/_list/shards\n/_list/shards/{index}\n"
            .to_owned(),
    ))
}

/// Handles `GET /_list/indices`: a page of every index.
///
/// # Errors
///
/// Those of `GET /_cat/indices`, and a 400 for a bad `size`, `sort` or `next_token`.
#[utoipa::path(
    get,
    path = "/_list/indices",
    responses((status = 200, description = "A page of the indices, oldest first, and the token of the next page."))
)]
pub async fn indices(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    indices_of(engine, cluster, "_all", &uri, &query).await
}

/// Handles `GET /_list/indices/{index}`.
///
/// # Errors
///
/// As [`indices`], and a 404 when a concrete name does not exist.
#[utoipa::path(
    get,
    path = "/_list/indices/{index}",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "A page of these indices, oldest first, and the token of the next page."))
)]
pub async fn indices_some(
    State(engine): State<Arc<Engine>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    indices_of(engine, cluster, &index, &uri, &query).await
}

/// Handles `GET /_list/shards`: a page of every shard copy.
///
/// # Errors
///
/// Those of `GET /_cat/shards`, and a 400 for a bad `size`, `sort` or `next_token`.
#[utoipa::path(
    get,
    path = "/_list/shards",
    responses((status = 200, description = "A page of the shard copies, by the age of their index, and the token of the next page."))
)]
pub async fn shards(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let every = with_hidden("_all");
    shards_of(engine, &node, cluster, &every, &uri, &query).await
}

/// Handles `GET /_list/shards/{index}`. A name of nothing is passed over, and a wildcard finds only open indices.
///
/// # Errors
///
/// As [`shards`].
#[utoipa::path(
    get,
    path = "/_list/shards/{index}",
    params(("index" = String, Path, description = "A comma list of index names, `*` wildcards or `_all`.")),
    responses((status = 200, description = "A page of the shard copies of these indices, and the token of the next page."))
)]
pub async fn shards_some(
    State(engine): State<Arc<Engine>>,
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let open = States::OPEN.mark(&index);
    shards_of(engine, &node, cluster, &open, &uri, &query).await
}

/// The indices that `expr` names.
fn metas(engine: &Engine, expr: &str) -> Result<Vec<IndexMeta>, OpenSearchError> {
    let catalog = engine.catalog();
    let names = catalog.resolve_for(expr, Level::MetadataRead)?;
    Ok(names.iter().filter_map(|name| catalog.get(name)).collect())
}

/// `rows` in the order of their `places`. One that has none was made since the page was cut.
fn placed<R, K: std::hash::Hash + Eq>(
    rows: Vec<R>,
    places: &HashMap<K, usize>,
    of: impl Fn(&R) -> K,
) -> Vec<R> {
    let rows = rows.into_iter();
    let mut rows: Vec<(usize, R)> = rows
        .filter_map(|row| Some((*places.get(&of(&row))?, row)))
        .collect();
    rows.sort_by_key(|(place, _)| *place);
    rows.into_iter().map(|(_, row)| row).collect()
}

async fn indices_of(
    engine: Arc<Engine>,
    cluster: Option<Arc<Cluster>>,
    expr: &str,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    if params::last(query, "system").is_some() {
        return Err(OpenSearchError::illegal_argument(
            "parameter [system] is not supported by the [_list/indices] API",
        )
        .into());
    }
    let known = [index_options::OPTIONS, PAGE, &["bytes"]].concat();
    if let Some(help) = INDICES.check(uri, query, &known)? {
        return Ok(help);
    }
    let page = Page::read(Of::Indices, query)?;
    for _ in 1..ATTEMPTS {
        let answer = indices_on(&page, Arc::clone(&engine), cluster.clone(), expr, query).await;
        if !is_outdated(&answer) {
            return answer;
        }
    }
    indices_on(&page, engine, cluster, expr, query).await
}

async fn indices_on(
    page: &Page,
    engine: Arc<Engine>,
    cluster: Option<Arc<Cluster>>,
    expr: &str,
    query: &[(String, String)],
) -> Result<Response, Response> {
    let expr = index_options::available_or_none(engine.catalog(), query, expr, Closed::Kept)?;
    let (listed, next) = page.indices(metas(&engine, &expr)?);
    let names: Vec<String> = listed.into_iter().map(|meta| meta.name).collect();
    let rows = if names.is_empty() {
        Vec::new()
    } else {
        rows_of(engine, cluster, names.join(","), INDICES.counts(query)).await?
    };
    let places = names.into_iter().enumerate();
    let places = places.map(|(place, name)| (name, place)).collect();
    let rows = placed(rows, &places, |row| row.meta.name.clone());
    INDICES.page(query, &rows, cell, Some(&next))
}

async fn shards_of(
    engine: Arc<Engine>,
    node: &Node,
    cluster: Option<Arc<Cluster>>,
    expr: &str,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    if let Some(help) = SHARDS.check(uri, query, &[PAGE, &["bytes"]].concat())? {
        return Ok(help);
    }
    let page = Page::read(Of::Shards, query)?;
    for _ in 1..ATTEMPTS {
        let (engine, cluster) = (Arc::clone(&engine), cluster.clone());
        let answer = shards_on(&page, engine, node, cluster, expr, query).await;
        if !is_outdated(&answer) {
            return answer;
        }
    }
    shards_on(&page, engine, node, cluster, expr, query).await
}

async fn shards_on(
    page: &Page,
    engine: Arc<Engine>,
    node: &Node,
    cluster: Option<Arc<Cluster>>,
    expr: &str,
    query: &[(String, String)],
) -> Result<Response, Response> {
    let known = engine.catalog().known(expr);
    if let Some(expr) = &known {
        Table::Shards.check(&engine, expr)?;
    }
    let listed = known.map_or_else(|| Ok(Vec::new()), |expr| metas(&engine, &expr))?;
    let (listed, next) = page.shards(listed, |_| true)?;
    let mut copies: Vec<ShardCopy> = Vec::new();
    let mut open: Vec<&str> = Vec::new();
    for (meta, _) in &listed {
        if meta.closed {
            if !copies.iter().any(|copy| copy.meta.name == meta.name) {
                copies.extend(closed_copies(meta));
            }
        } else if open.last() != Some(&meta.name.as_str()) {
            open.push(&meta.name);
        }
    }
    if !open.is_empty() {
        copies
            .extend(copies_of(engine, node, cluster, open.join(","), SHARDS.counts(query)).await?);
    }
    let places = listed.into_iter().enumerate();
    let places = places
        .map(|(place, (meta, shard))| ((meta.name, shard), place))
        .collect();
    let copies = placed(copies, &places, |copy| (copy.meta.name.clone(), copy.shard));
    SHARDS.page(query, &copies, shard_cell, Some(&next))
}
