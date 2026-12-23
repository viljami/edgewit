//! `GET /_cat/count[/{index}]` and `GET /_cat/aliases[/{alias}]`.
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-count/>
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-aliases/>

use edgewit_core::settings::{Level, blocks};
use std::{collections::BTreeMap, sync::Arc};

use axum::{
    Extension,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    alias::{self, Alias},
    engine::Engine,
    search,
};

use super::{PARAMS, answer, epoch_and_time};
use crate::{
    indices::blocking,
    params,
    security::{
        Caller,
        restrictions::{self, Reader},
    },
    state::AppState,
};

/// `_cat/count`'s columns.
const COUNT: [&str; 3] = ["epoch", "timestamp", "count"];

/// `_cat/aliases`' columns, in OpenSearch's order.
const ALIASES: [&str; 6] = [
    "alias",
    "index",
    "filter",
    "routing.index",
    "routing.search",
    "is_write_index",
];

/// Handles `GET /_cat/count`: the searchable documents of every index.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a bad `format`, `v`, `h` or `?pretty`.
#[utoipa::path(
    get,
    path = "/_cat/count",
    responses((status = 200, description = "The document count, as one row."))
)]
pub async fn count_all(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    count(state, reader, "_all".to_owned(), &uri, &query).await
}

/// Handles `GET /_cat/count/{index}`: the searchable documents of the indices an expression resolves to, through
/// alias filters.
///
/// # Errors
///
/// As [`count_all`], and a 404 when a concrete name does not exist.
#[utoipa::path(
    get,
    path = "/_cat/count/{index}",
    params(("index" = String, Path, description = "A comma list of index names, aliases, `*` wildcards or `_all`.")),
    responses((status = 200, description = "The document count, as one row."))
)]
pub async fn count_some(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    count(state, reader, index, &uri, &query).await
}

async fn count(
    state: AppState,
    reader: Reader,
    expr: String,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let engine = state.engine;
    if let Some(cluster) = state.cluster {
        // In a cluster the count fans out as `_count` does; the shards no node holds are left out.
        let answer = crate::cluster::search::count(
            (&cluster, &engine, &reader),
            &expr,
            b"{}",
            crate::preference::Preference::default(),
        )
        .await?;
        let total = answer["count"].as_u64().unwrap_or(0);
        return reply(query, total);
    }
    let total = blocking(move || {
        let (targets, filters) = restrictions::targets(&engine, &reader, &expr)?;
        let targets = crate::preference::Only::default().keep(&engine, &expr, targets);
        let match_all = search::query::Query::MatchAll { boost: 1.0 };
        search::count_filtered(&targets, &match_all, &filters)
    })
    .await?;
    reply(query, total)
}

/// The `_cat/count` row for `total` documents.
fn reply(query: &[(String, String)], total: u64) -> Result<Response, Response> {
    let (epoch, timestamp) = epoch_and_time();
    answer(query, "count", &COUNT, &[total], |total, column| {
        Some(match column {
            "epoch" => epoch.clone(),
            "timestamp" => timestamp.clone(),
            _ => total.to_string(),
        })
    })
}

/// One alias of one index.
struct Row {
    alias: String,
    index: String,
    config: Alias,
}

/// Handles `GET /_cat/aliases`: every alias of every index.
///
/// # Errors
///
/// As [`count_all`].
#[utoipa::path(
    get,
    path = "/_cat/aliases",
    responses((status = 200, description = "Every alias of every index, one row each."))
)]
pub async fn aliases_all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    aliases(engine, None, &uri, &query).await
}

/// Handles `GET /_cat/aliases/{alias}`: the aliases a comma list of names or `*` patterns matches.
///
/// # Errors
///
/// As [`count_all`].
#[utoipa::path(
    get,
    path = "/_cat/aliases/{alias}",
    params(("alias" = String, Path, description = "A comma list of alias names or `*` patterns.")),
    responses((status = 200, description = "The matching aliases, one row each."))
)]
pub async fn aliases_some(
    State(engine): State<Arc<Engine>>,
    Path(alias): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    aliases(engine, Some(alias), &uri, &query).await
}

async fn aliases(
    engine: Arc<Engine>,
    names: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let patterns: Vec<String> = names
        .filter(|names| names != "_all")
        .map(|names| names.split(',').map(str::to_owned).collect())
        .unwrap_or_default();
    let mut rows: Vec<Row> = blocking(move || {
        let metas = engine.catalog().list();
        blocks::check(&metas, Level::MetadataRead)?;
        // Every backing index of a data stream shows the aliases of that stream.
        let owners: BTreeMap<_, _> = metas.iter().flat_map(alias::owners).collect();
        Ok(owners
            .into_iter()
            .flat_map(|(owner, aliases)| {
                aliases.into_iter().map(move |(alias, config)| Row {
                    alias: alias.clone(),
                    index: owner.to_owned(),
                    config: config.clone(),
                })
            })
            .collect())
    })
    .await?;
    rows.retain(|row| {
        patterns.is_empty()
            || patterns
                .iter()
                .any(|pattern| edgewit_core::catalog::glob_matches(pattern, &row.alias))
    });
    rows.sort_by(|a, b| (&a.alias, &a.index).cmp(&(&b.alias, &b.index)));
    answer(query, "aliases", &ALIASES, &rows, |row, column| {
        Some(match column {
            "alias" => row.alias.clone(),
            "index" => row.index.clone(),
            "filter" if row.config.filter.is_some() => "*".to_owned(),
            "routing.index" => shown(row.config.index_routing.as_deref()),
            "routing.search" => shown(row.config.search_routing.as_deref()),
            "is_write_index" => row
                .config
                .is_write_index
                .map_or_else(|| "-".to_owned(), |write| write.to_string()),
            _ => "-".to_owned(),
        })
    })
}

/// A routing as `_cat/aliases` shows it: `-` for none, and for an empty one.
fn shown(routing: Option<&str>) -> String {
    routing
        .filter(|routing| !routing.is_empty())
        .unwrap_or("-")
        .to_owned()
}
