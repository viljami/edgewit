//! The API of the tasks: `_plugins/_ml/tasks`. Those of models that run inside Edgewit take a while.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_ml::{registry, task::Task};

use super::{Params, Searched, checked, store};
use crate::{error::OpenSearchError, render, state::AppState};

/// Handles `GET /_plugins/_ml/tasks/{id}`: the task.
///
/// # Errors
///
/// 404 without it.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/tasks/{id}",
    params(("id" = String, Path, description = "The task.")),
    responses(
        (status = 200, description = "The task."),
        (status = 404, description = "No such task.")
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
    let found = registry.task(&id).map_err(OpenSearchError::from)?;
    Ok(render::json(&found.show(), pretty))
}

/// Handles `DELETE /_plugins/_ml/tasks/{id}`: removes a task.
///
/// # Errors
///
/// The file cannot be written.
#[utoipa::path(
    delete,
    path = "/_plugins/_ml/tasks/{id}",
    params(("id" = String, Path, description = "The task.")),
    responses(
        (status = 200, description = "It is gone.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let answer = store::change(&state, move |registry, _| Ok(registry.delete_task(&id))).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_ml/tasks/_search`: searches the tasks.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/tasks/_search",
    responses(
        (status = 200, description = "The tasks that match."),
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
        what: "tasks",
        index: registry::TASKS,
        table: &registry.tasks,
        show: Task::show,
    };
    Ok(super::search(&body, &searched, pretty)?)
}

/// Handles `POST /_plugins/_ml/tasks/_search`: the search of `GET`.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/tasks/_search",
    responses(
        (status = 200, description = "The tasks that match."),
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
