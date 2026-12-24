//! `POST /{index}/_update_by_query`: writes every document a query matches again with its current source, so it is
//! indexed with the index's mappings as they are now. Scripts are refused: Edgewit has no scripting language.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-by-query/>

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::delete_by_query::Rewrite;

use crate::{
    security::{Caller, restrictions::Reader},
    state::AppState,
};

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
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    headers: axum::http::HeaderMap,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let request = (&uri, &headers);
    let state = (state, Reader::new(caller.as_deref()));
    crate::delete_by_query::by_query(state, index, request, &query, &body, Rewrite::Update).await
}
