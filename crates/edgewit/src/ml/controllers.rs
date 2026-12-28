//! The API of the controllers: `_plugins/_ml/controllers`. A controller says how often each user may call a model
//! (ADR 0373).

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};

use super::{Params, checked, parse, settings, store};
use crate::{error::OpenSearchError, node::Node, render, state::AppState};

/// Refuses every request while the cluster has no controllers.
fn check_on(node: &Node) -> Result<(), OpenSearchError> {
    if node.settings.is_on(settings::CONTROLLERS) {
        return Ok(());
    }
    Err(settings::disabled("Controller", settings::CONTROLLERS).into())
}

/// Handles `POST /_plugins/_ml/controllers/{id}`: gives a model a controller, in place of any that it has.
///
/// # Errors
///
/// 400 for a limit that cannot be used, 403 for a kind of model that has no controller, 404 without the model.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/controllers/{id}",
    params(("id" = String, Path, description = "The model.")),
    responses(
        (status = 200, description = "The model has the controller."),
        (status = 400, description = "It cannot be used."),
        (status = 403, description = "Such a model has no controller."),
        (status = 404, description = "No such model.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let body = parse(&body, "Create model controller request has empty body")?;
    check_on(&state.node)?;
    let answer = store::change(&state, move |registry, _| {
        registry.create_controller(&id, &body)
    });
    Ok(render::json(&answer.await?, pretty))
}

/// Handles `GET /_plugins/_ml/controllers/{id}`: the controller of a model.
///
/// # Errors
///
/// 404 without it.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/controllers/{id}",
    params(("id" = String, Path, description = "The model.")),
    responses(
        (status = 200, description = "The controller."),
        (status = 404, description = "The model has none.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    check_on(&state.node)?;
    let registry = store::read(&state).await?;
    let found = registry.controller(&id).map_err(OpenSearchError::from)?;
    Ok(render::json(&found.show(&id), pretty))
}

/// Handles `PUT /_plugins/_ml/controllers/{id}`: changes the limits of the users that the body names.
///
/// # Errors
///
/// 400 for a limit that cannot be used, 404 without the model, 409 when it has no controller.
#[utoipa::path(
    put,
    path = "/_plugins/_ml/controllers/{id}",
    params(("id" = String, Path, description = "The model.")),
    responses(
        (status = 200, description = "It was changed."),
        (status = 400, description = "It cannot be used."),
        (status = 404, description = "No such model."),
        (status = 409, description = "The model has no controller.")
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
    let body = parse(&body, "Update model controller request has empty body")?;
    check_on(&state.node)?;
    let answer = store::change(&state, move |registry, _| {
        registry.update_controller(&id, &body)
    });
    Ok(render::json(&answer.await?, pretty))
}

/// Handles `DELETE /_plugins/_ml/controllers/{id}`: removes the controller of a model.
///
/// # Errors
///
/// 404 without it.
#[utoipa::path(
    delete,
    path = "/_plugins/_ml/controllers/{id}",
    params(("id" = String, Path, description = "The model.")),
    responses(
        (status = 200, description = "It is gone."),
        (status = 404, description = "The model has none.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    check_on(&state.node)?;
    let answer = store::change(&state, move |registry, _| registry.delete_controller(&id));
    Ok(render::json(&answer.await?, pretty))
}
