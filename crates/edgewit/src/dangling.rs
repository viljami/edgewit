//! `/_dangling` (ADR 0401): the indices on the disk of a node that the cluster does not know. Edgewit's nodes delete what
//! the cluster has no index for, and a node alone knows all that it has, so there is never one to list, import or delete.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/dangling-index/>

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::error::IndexError;
use serde_json::json;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    cluster::Cluster, documented, error::OpenSearchError, node::Node, params, render,
    state::AppState,
};

type Parameters = Query<Vec<(String, String)>>;

/// Handles `GET /_dangling`.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_dangling",
    responses((status = 200, description = "`dangling_indices`, an empty list.", content_type = "application/json"))
)]
pub async fn list(
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let nodes = cluster.map_or(1, |cluster| cluster.state().live_members().count());
    let body = json!({
        "_nodes": {"total": nodes, "successful": nodes, "failed": 0},
        "cluster_name": node.cluster_name,
        "dangling_indices": [],
    });
    Ok(render::json(&body, pretty))
}

/// Handles `POST /_dangling/{index_uuid}`.
///
/// # Errors
///
/// 400: there is no such index.
#[utoipa::path(
    post,
    path = "/_dangling/{index_uuid}",
    params(("index_uuid" = String, Path, description = "The uuid of a dangling index.")),
    responses((status = 400, description = "There is no such index.", content_type = "application/json"))
)]
pub async fn import(
    Path(uuid): Path<String>,
    uri: Uri,
    Query(query): Parameters,
) -> OpenSearchError {
    none(&uuid, &uri, &query)
}

/// Handles `DELETE /_dangling/{index_uuid}`.
///
/// # Errors
///
/// 400: there is no such index.
#[utoipa::path(
    delete,
    path = "/_dangling/{index_uuid}",
    params(("index_uuid" = String, Path, description = "The uuid of a dangling index.")),
    responses((status = 400, description = "There is no such index.", content_type = "application/json"))
)]
pub async fn delete(
    Path(uuid): Path<String>,
    uri: Uri,
    Query(query): Parameters,
) -> OpenSearchError {
    none(&uuid, &uri, &query)
}

fn none(uuid: &str, uri: &Uri, query: &[(String, String)]) -> OpenSearchError {
    let allowed = [
        "accept_data_loss",
        "timeout",
        "cluster_manager_timeout",
        "master_timeout",
    ];
    let wrong = params::check(uri, query, &allowed)
        .and_then(|()| params::boolean(query, "accept_data_loss").map(drop))
        .and_then(|()| params::time_value(query, "timeout"));
    let missing = || {
        let why = format!("No dangling index found for UUID [{uuid}]");
        IndexError::illegal_argument(why).into()
    };
    wrong.err().unwrap_or_else(missing)
}

/// The routes of dangling indices.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::GET], routes!(list)))
        .routes(documented(
            &[Method::DELETE, Method::POST],
            routes!(import, delete),
        ))
}
