//! `/_plugins/_query/_datasources` (ADR 0402): the data outside OpenSearch that SQL and PPL read, such as Prometheus.
//! Edgewit reads its own indices only, so there is none, and none can be made.
//! <https://docs.opensearch.org/3.10/dashboards/management/data-sources/>

use axum::{
    extract::{Path, Query},
    http::{StatusCode, Uri, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use serde_json::json;

use crate::{params, render};

type Parameters = Query<Vec<(String, String)>>;

/// Handles `GET /_plugins/_query/_datasources`.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_query/_datasources",
    responses((status = 200, description = "An empty list."))
)]
pub async fn list(uri: Uri, Query(query): Parameters) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    Ok(render::json(&json!([]), render::is_pretty(&query)?))
}

/// Handles `GET /_plugins/_query/_datasources/{name}`.
///
/// # Errors
///
/// 404: there is none of this name.
#[utoipa::path(
    get,
    path = "/_plugins/_query/_datasources/{name}",
    params(("name" = String, Path, description = "The name of a data source.")),
    responses((status = 404, description = "There is no data source."))
)]
pub async fn get(Path(name): Path<String>, uri: Uri, Query(query): Parameters) -> Response {
    missing(
        &uri,
        &query,
        &format!("DataSource with name {name} doesn't exist."),
    )
}

/// Handles `DELETE /_plugins/_query/_datasources/{name}`.
///
/// # Errors
///
/// As [`get`].
#[utoipa::path(
    delete,
    path = "/_plugins/_query/_datasources/{name}",
    params(("name" = String, Path, description = "The name of a data source.")),
    responses((status = 404, description = "There is no data source."))
)]
pub async fn delete(Path(name): Path<String>, uri: Uri, Query(query): Parameters) -> Response {
    missing(
        &uri,
        &query,
        &format!("Datasource with name: {name} doesn't exist"),
    )
}

fn missing(uri: &Uri, query: &[(String, String)], details: &str) -> Response {
    if let Err(refused) = params::check(uri, query, &[]) {
        return refused.into_response();
    }
    let body = json!({
        "status": 404,
        "error": {
            "type": "DataSourceNotFoundException",
            "reason": "There was internal problem at backend",
            "details": details,
        },
    });
    let kind = [(CONTENT_TYPE, "application/json; charset=UTF-8")];
    (StatusCode::NOT_FOUND, kind, format!("{body:#}")).into_response()
}
