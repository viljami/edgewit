//! `GET /_cat/plugins`: the plugins of each node. Edgewit has none, so the list is empty.
//! <https://docs.opensearch.org/3.10/api-reference/cat/cat-plugins/>

use axum::{extract::Query, http::Uri, response::Response};

use super::{PARAMS, answer};
use crate::params;

/// `_cat/plugins`' columns, in OpenSearch's order.
const COLUMNS: [&str; 3] = ["name", "component", "version"];

/// Handles `GET /_cat/plugins`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter, a bad `format`, `v`, `h` or `?pretty`.
#[utoipa::path(
    get,
    path = "/_cat/plugins",
    responses((status = 200, description = "The installed plugins: none."))
)]
pub async fn plugins(
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, PARAMS)?;
    let none: [(); 0] = [];
    answer(&query, "plugins", &COLUMNS, &none, |(), _| None)
}
