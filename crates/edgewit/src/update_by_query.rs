//! `POST /{index}/_update_by_query`: writes every document a query matches again with its current source, so it is
//! indexed with the index's mappings as they are now. Scripts are refused: Edgewit has no scripting language.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-by-query/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{delete_by_query::Rewrite, engine::Engine};

/// Handles `POST /{index}/_update_by_query`, with the parameters of `_delete_by_query`.
///
/// # Errors
///
/// 400 for a bad parameter or body (a script included), 404 for a missing index, 409 when a document was gone by
/// the time it was written and `conflicts` is not `proceed`, 503 during recovery.
#[utoipa::path(
    post,
    path = "/{index}/_update_by_query",
    params(("index" = String, Path, description = "An index expression: names, aliases, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`total`, `updated`, `batches` and the other counters."))
)]
pub async fn post(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    crate::delete_by_query::by_query(engine, index, &uri, &query, &body, Rewrite::Update).await
}
