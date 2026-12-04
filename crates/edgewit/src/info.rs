//! `GET /` and `HEAD /`: OpenSearch's cluster information API.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/info/>

use axum::{extract::Query, http::Uri, response::Response};
use serde_json::json;

use crate::{params, render};

/// The OpenSearch version Edgewit is compatible with and reports (spec §1).
pub const OPENSEARCH_VERSION: &str = "3.10.1";

const BUILD_HASH: &str = match option_env!("EDGEWIT_BUILD_HASH") {
    Some(hash) => hash,
    None => "unknown",
};

const BUILD_DATE: &str = match option_env!("EDGEWIT_BUILD_DATE") {
    Some(date) => date,
    None => "1970-01-01T00:00:00Z",
};

/// Handles `GET /`. axum answers `HEAD /` with the same headers and no body.
///
/// # Errors
///
/// A 400 response for an unrecognized parameter or when `?pretty` is not a boolean.
#[utoipa::path(
    method(get, head),
    path = "/",
    responses((status = 200, description = "Cluster information.", content_type = "application/json"))
)]
pub async fn root(
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let body = json!({
        "name": "edgewit",
        "cluster_name": "edgewit",
        "cluster_uuid": "edgewit-single-node",
        "version": {
            "distribution": "opensearch",
            "number": OPENSEARCH_VERSION,
            "build_type": "edgewit",
            "build_hash": BUILD_HASH,
            "build_date": BUILD_DATE,
            "build_snapshot": false,
            "lucene_version": "none",
            "minimum_wire_compatibility_version": OPENSEARCH_VERSION,
            "minimum_index_compatibility_version": OPENSEARCH_VERSION,
        },
        "tagline": "The OpenSearch Project: https://opensearch.org/",
    });
    Ok(render::json(&body, pretty))
}
