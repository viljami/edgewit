//! `GET|POST /_analyze` and `/{index}/_analyze`: the tokens an analyzer, or a tokenizer and filters, make of a text
//! (ADR 0044).
//! <https://docs.opensearch.org/3.10/api-reference/analyze-apis/>

use edgewit_core::settings::Level;
use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{analysis, catalog::Catalog};

use crate::{error::OpenSearchError, indices::blocking, params, render};

type Params = Query<Vec<(String, String)>>;

/// Handles `GET /_analyze`.
///
/// # Errors
///
/// 400 for a body OpenSearch refuses or an analyzer, tokenizer or filter that Edgewit does not have.
#[utoipa::path(
    get,
    path = "/_analyze",
    responses((status = 200, description = "The tokens of each text."))
)]
pub async fn get_all(uri: Uri, Query(query): Params, body: Bytes) -> Result<Response, Response> {
    answer(None, None, &uri, &query, &body).await
}

/// Handles `POST /_analyze`, as `GET`.
///
/// # Errors
///
/// As [`get_all`].
#[utoipa::path(
    post,
    path = "/_analyze",
    responses((status = 200, description = "The tokens of each text."))
)]
pub async fn post_all(uri: Uri, Query(query): Params, body: Bytes) -> Result<Response, Response> {
    answer(None, None, &uri, &query, &body).await
}

/// Handles `GET /{index}/_analyze`: as `/_analyze`, with the index's fields and analyzers.
///
/// # Errors
///
/// As [`get_all`], and 404 for a missing index.
#[utoipa::path(
    get,
    path = "/{index}/_analyze",
    params(("index" = String, Path, description = "An index or an alias of one index.")),
    responses((status = 200, description = "The tokens of each text."))
)]
pub async fn get(
    State(catalog): State<Arc<Catalog>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    answer(Some(catalog), Some(index), &uri, &query, &body).await
}

/// Handles `POST /{index}/_analyze`, as `GET`.
///
/// # Errors
///
/// As [`get`].
#[utoipa::path(
    post,
    path = "/{index}/_analyze",
    params(("index" = String, Path, description = "An index or an alias of one index.")),
    responses((status = 200, description = "The tokens of each text."))
)]
pub async fn post(
    State(catalog): State<Arc<Catalog>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    answer(Some(catalog), Some(index), &uri, &query, &body).await
}

async fn answer(
    catalog: Option<Arc<Catalog>>,
    index: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
    body: &[u8],
) -> Result<Response, Response> {
    params::check(uri, query, &[])?;
    let pretty = render::is_pretty(query)?;
    let mut request =
        analysis::request::parse(body, index.is_some()).map_err(OpenSearchError::from)?;
    let answer = blocking(move || {
        let meta = match (catalog, index) {
            (Some(catalog), Some(index)) => {
                let name = catalog.single_index(&index)?;
                catalog.check_blocks(std::slice::from_ref(&name), Level::Read)?;
                catalog.get(&name)
            }
            _ => None,
        };
        if let Some(meta) = &meta {
            request.max_tokens = meta.settings.max_tokens();
        }
        analysis::run::analyze(&request, meta.as_ref().map(|meta| &meta.mappings))
    })
    .await?;
    Ok(render::json(&answer, pretty))
}
