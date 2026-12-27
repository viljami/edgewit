//! The API of the model groups: `_plugins/_ml/model_groups`.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_ml::{group::Group, registry};

use super::{Params, Searched, checked, parse, store};
use crate::{error::OpenSearchError, render, state::AppState};

/// Handles `POST /_plugins/_ml/model_groups/_register`: makes a model group.
///
/// # Errors
///
/// 400 for a group that cannot be used, or whose name is taken.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/model_groups/_register",
    responses(
        (status = 200, description = "Its `model_group_id`."),
        (status = 400, description = "It cannot be used.")
    )
)]
pub async fn register(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let body = parse(&body, "Model group request has empty body")?;
    let answer =
        store::change(&state, move |registry, at| registry.create_group(&body, at)).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_ml/model_groups/{id}`: the model group.
///
/// # Errors
///
/// 404 without it.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/model_groups/{id}",
    params(("id" = String, Path, description = "The model group.")),
    responses(
        (status = 200, description = "The model group."),
        (status = 404, description = "No such model group.")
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
    let found = registry.group(&id).map_err(OpenSearchError::from)?;
    Ok(render::json(&found.show(), pretty))
}

/// Handles `PUT /_plugins/_ml/model_groups/{id}`: changes a model group.
///
/// # Errors
///
/// 400 for a change that cannot be used, 404 without the group.
#[utoipa::path(
    put,
    path = "/_plugins/_ml/model_groups/{id}",
    params(("id" = String, Path, description = "The model group.")),
    responses(
        (status = 200, description = "It was changed."),
        (status = 400, description = "It cannot be used."),
        (status = 404, description = "No such model group.")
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
    let body = parse(&body, "Model group request has empty body")?;
    let answer = store::change(&state, move |registry, at| {
        registry.update_group(&id, &body, at)
    })
    .await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `DELETE /_plugins/_ml/model_groups/{id}`: removes a model group without models.
///
/// # Errors
///
/// 409 while it has models.
#[utoipa::path(
    delete,
    path = "/_plugins/_ml/model_groups/{id}",
    params(("id" = String, Path, description = "The model group.")),
    responses(
        (status = 200, description = "It is gone."),
        (status = 409, description = "It has models.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let answer = store::change(&state, move |registry, _| registry.delete_group(&id)).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_ml/model_groups/_search`: searches the model groups.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/model_groups/_search",
    responses(
        (status = 200, description = "The model groups that match."),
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
        what: "model groups",
        index: registry::GROUPS,
        table: &registry.groups,
        show: Group::show,
    };
    Ok(super::search(&body, &searched, pretty)?)
}

/// Handles `POST /_plugins/_ml/model_groups/_search`: the search of `GET`.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/model_groups/_search",
    responses(
        (status = 200, description = "The model groups that match."),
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
