//! The API of the connectors: `_plugins/_ml/connectors`.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_ml::{Refusal, connector::Connector, registry};

use super::{Params, Searched, checked, parse, store, trust};
use crate::{error::OpenSearchError, render, state::AppState};

/// Handles `POST /_plugins/_ml/connectors/_create`: makes a connector.
///
/// # Errors
///
/// 400 for a connector that cannot be used, or a URL that the cluster does not trust.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/connectors/_create",
    responses(
        (status = 200, description = "Its `connector_id`."),
        (status = 400, description = "It cannot be used.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    if body.is_empty() {
        let refusal = Refusal {
            kind: "i_o_exception",
            ..Refusal::status(500, "Create Connector request has empty body")
        };
        return Err(OpenSearchError::from(refusal).into());
    }
    let body = parse(&body, "")?;
    let trust = trust(&state);
    let answer = store::change(&state, move |registry, at| {
        registry.create_connector(&body, at, &trust)
    })
    .await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_ml/connectors/{id}`: the connector, without its credentials.
///
/// # Errors
///
/// 404 without it.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/connectors/{id}",
    params(("id" = String, Path, description = "The connector.")),
    responses(
        (status = 200, description = "The connector."),
        (status = 404, description = "No such connector.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let registry = store::read(&state).await?;
    let found = registry.connector(&id).map_err(OpenSearchError::from)?;
    Ok(render::json(&found.show(), pretty))
}

/// Handles `PUT /_plugins/_ml/connectors/{id}`: changes a connector, also for the models that use it.
///
/// # Errors
///
/// 400 for a change that cannot be used, 404 without the connector.
#[utoipa::path(
    put,
    path = "/_plugins/_ml/connectors/{id}",
    params(("id" = String, Path, description = "The connector.")),
    responses(
        (status = 200, description = "It was changed."),
        (status = 400, description = "It cannot be used."),
        (status = 404, description = "No such connector.")
    )
)]
pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let body = parse(&body, "Failed to update connector: Request body is empty")?;
    let trust = trust(&state);
    let answer = store::change(&state, move |registry, at| {
        registry.update_connector(&id, &body, at, &trust)
    })
    .await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `DELETE /_plugins/_ml/connectors/{id}`: removes a connector.
///
/// # Errors
///
/// 409 while a model uses it.
#[utoipa::path(
    delete,
    path = "/_plugins/_ml/connectors/{id}",
    params(("id" = String, Path, description = "The connector.")),
    responses(
        (status = 200, description = "It is gone."),
        (status = 409, description = "A model uses it.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let answer = store::change(&state, move |registry, _| registry.delete_connector(&id)).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_ml/connectors/_search`: searches the connectors.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/connectors/_search",
    responses(
        (status = 200, description = "The connectors that match."),
        (status = 400, description = "A search that Edgewit cannot run.")
    )
)]
pub async fn search(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let registry = store::read(&state).await?;
    let searched = Searched {
        what: "connectors",
        index: registry::CONNECTORS,
        table: &registry.connectors,
        show: Connector::show,
    };
    Ok(super::search(&body, &searched, pretty)?)
}

/// Handles `POST /_plugins/_ml/connectors/_search`: the search of `GET`.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/connectors/_search",
    responses(
        (status = 200, description = "The connectors that match."),
        (status = 400, description = "A search that Edgewit cannot run.")
    )
)]
pub async fn search_post(
    state: State<AppState>,
    uri: Uri,
    query: Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    search(state, uri, query, body).await
}
