//! `GET /` and `HEAD /`: OpenSearch's cluster information API.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/info/>

use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use serde_json::json;

use crate::{node::Node, params, render};

/// The OpenSearch version Edgewit is compatible with and reports (spec §1).
pub const OPENSEARCH_VERSION: &str = "3.10.1";

/// What OpenSearch 3.10.1 itself reports; the compat oracle re-validates these on a version bump (spec §1).
const MINIMUM_WIRE_COMPATIBILITY_VERSION: &str = "2.19.0";
const MINIMUM_INDEX_COMPATIBILITY_VERSION: &str = "2.0.0";

pub(crate) const BUILD_HASH: &str = match option_env!("EDGEWIT_BUILD_HASH") {
    Some(hash) => hash,
    None => "unknown",
};

pub(crate) const BUILD_DATE: &str = match option_env!("EDGEWIT_BUILD_DATE") {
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
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<crate::cluster::Cluster>>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let uuid = cluster_uuid(&node, cluster.as_deref());
    let body = json!({
        "name": node.name,
        "cluster_name": node.cluster_name,
        "cluster_uuid": uuid,
        "version": {
            "distribution": "opensearch",
            "number": OPENSEARCH_VERSION,
            "build_type": "edgewit",
            "build_hash": BUILD_HASH,
            "build_date": BUILD_DATE,
            "build_snapshot": false,
            "lucene_version": "none",
            "minimum_wire_compatibility_version": MINIMUM_WIRE_COMPATIBILITY_VERSION,
            "minimum_index_compatibility_version": MINIMUM_INDEX_COMPATIBILITY_VERSION,
        },
        "tagline": "The OpenSearch Project: https://opensearch.org/",
    });
    Ok(render::json(&body, pretty))
}

/// The cluster's uuid; in a cluster, OpenSearch shows `_na_` until the elected cluster manager has published it.
pub(crate) fn cluster_uuid(node: &Node, cluster: Option<&crate::cluster::Cluster>) -> String {
    cluster.map_or_else(
        || node.cluster_uuid.clone(),
        |cluster| {
            Some(cluster.state().cluster_uuid.clone())
                .filter(|uuid| !uuid.is_empty())
                .unwrap_or_else(|| "_na_".to_owned())
        },
    )
}
