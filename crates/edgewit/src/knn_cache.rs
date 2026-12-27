//! `_plugins/_knn/warmup` and `_plugins/_knn/clear_cache` (ADR 0363): the first reads the vectors of indices into memory
//! before a query needs them. The second has nothing to do: Edgewit keeps no vectors in memory of its own.
//! <https://docs.opensearch.org/3.10/vector-search/api/knn/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_core::{catalog::Catalog, engine::Engine, mapping::SearchedBy};

use crate::{copies, error::OpenSearchError, indices::blocking, params, render, wildcards};

#[derive(Clone, Copy)]
enum Operation {
    WarmUp,
    ClearCache,
}

async fn run(
    engine: Arc<Engine>,
    operation: Operation,
    index: &str,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    params::check(uri, query, &[])?;
    let pretty = render::is_pretty(query)?;
    let index = wildcards::open_by_default(query, index);
    check(engine.catalog(), operation, &index)?;
    let done = blocking(move || match operation {
        Operation::WarmUp => engine.warm_vectors(&index),
        Operation::ClearCache => engine.on_copies(&index, |_| Ok(())),
    });
    Ok(copies::answer(done.await?, copies::Style::Told, pretty))
}

/// Refuses indices without `index.knn`.
fn check(catalog: &Catalog, operation: Operation, index: &str) -> Result<(), OpenSearchError> {
    let has_vectors = |name: &String| {
        let meta = catalog.get(name);
        meta.is_none_or(|meta| matches!(meta.settings.knn(), SearchedBy::Nearness))
    };
    if catalog.resolve(index)?.iter().all(has_vectors) {
        return Ok(());
    }
    let what = match operation {
        Operation::WarmUp => "Warm up",
        Operation::ClearCache => "ClearCache",
    };
    Err(OpenSearchError::plugin(
        StatusCode::INTERNAL_SERVER_ERROR,
        "k_n_n_invalid_indices_exception",
        format!("{what} request rejected. One or more indices have 'index.knn' set to false."),
    ))
}

/// Handles `GET /_plugins/_knn/warmup/{index}`.
///
/// # Errors
///
/// 404 for a missing index, 500 for one without `index.knn`.
#[utoipa::path(
    get,
    path = "/_plugins/_knn/warmup/{index}",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "The vectors were read into memory; `_shards` counts the copies."))
)]
pub async fn warm_up(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(engine, Operation::WarmUp, &index, &uri, &query).await
}

/// Handles `POST /_plugins/_knn/clear_cache/{index}`.
///
/// # Errors
///
/// Those of [`warm_up`].
#[utoipa::path(
    post,
    path = "/_plugins/_knn/clear_cache/{index}",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "Nothing was kept; `_shards` counts the copies."))
)]
pub async fn clear_cache(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    run(engine, Operation::ClearCache, &index, &uri, &query).await
}
