//! How the models are doing (ADR 0371): `_plugins/_ml/profile`. Each node answers for itself, as in [`super::stats`].

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_ml::profile::{Asked, What, by_model, by_node};
use serde_json::{Map, Value, json};

use super::{Params, checked, parse, stats::is_asked, store};
use crate::{error::OpenSearchError, params, render, state::AppState};

async fn answer(
    state: &AppState,
    (what, ids): (What, Option<&str>),
    (uri, query): (&Uri, &Params),
    body: &[u8],
) -> Result<Response, Response> {
    let pretty = checked(uri, query, &["view"])?;
    let asked = if body.is_empty() {
        Asked::named(what, ids)
    } else {
        Asked::read(&parse(body, "")?).map_err(OpenSearchError::from)?
    };
    let node = &state.node;
    let (mut models, mut tasks) = (Map::new(), Map::new());
    if is_asked(node, &asked.nodes) {
        let registry = store::read(state).await?;
        let ml = &node.ml;
        for (id, model, bytes) in ml.here(&registry) {
            if asked.wants_model(id) {
                let shown = ml.counts.times(id).show(model, &node.id, bytes);
                models.insert(id.to_owned(), shown);
            }
        }
        for id in ml.local.running() {
            let task = registry.tasks.get(&id).filter(|_| asked.wants_task(&id));
            if let Some(task) = task {
                tasks.insert(id, task.show());
            }
        }
    }
    let shown = match params::last(query, "view").unwrap_or("node") {
        "node" => by_node(&node.id, models, tasks),
        "model" => by_model(&node.id, models, tasks),
        _ => None,
    };
    let shown: Value = shown.unwrap_or_else(|| json!({}));
    Ok(render::json(&shown, pretty))
}

/// Handles `GET /_plugins/_ml/profile`: the models that each node can call, how long their last calls took, and the tasks
/// that are under way. A body can ask for some of that.
///
/// # Errors
///
/// 400 for a body that cannot be read.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/profile",
    params(("view" = Option<String>, Query, description = "`node` lists the models under each node, `model` the nodes under each model.")),
    responses(
        (status = 200, description = "The models and the tasks."),
        (status = 400, description = "The body cannot be read.")
    )
)]
pub async fn all(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&state, (What::Everything, None), (&uri, &query), &body).await
}

/// Handles `GET /_plugins/_ml/profile/models`: the models that each node can call.
///
/// # Errors
///
/// 400 for a body that cannot be read.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/profile/models",
    params(("view" = Option<String>, Query, description = "As without `models`.")),
    responses((status = 200, description = "The models."))
)]
pub async fn models(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&state, (What::Models, None), (&uri, &query), &body).await
}

/// Handles `GET /_plugins/_ml/profile/models/{model_id}`: some of the models.
///
/// # Errors
///
/// 400 for a body that cannot be read.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/profile/models/{model_id}",
    params(
        ("model_id" = String, Path, description = "The models, with commas between them."),
        ("view" = Option<String>, Query, description = "As without `models`.")
    ),
    responses((status = 200, description = "Those of them that a node can call."))
)]
pub async fn some_models(
    State(state): State<AppState>,
    Path(ids): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&state, (What::Models, Some(&ids)), (&uri, &query), &body).await
}

/// Handles `GET /_plugins/_ml/profile/tasks`: the tasks that are under way.
///
/// # Errors
///
/// 400 for a body that cannot be read.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/profile/tasks",
    params(("view" = Option<String>, Query, description = "As without `tasks`.")),
    responses((status = 200, description = "The tasks."))
)]
pub async fn tasks(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&state, (What::Tasks, None), (&uri, &query), &body).await
}

/// Handles `GET /_plugins/_ml/profile/tasks/{task_id}`: some of the tasks.
///
/// # Errors
///
/// 400 for a body that cannot be read.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/profile/tasks/{task_id}",
    params(
        ("task_id" = String, Path, description = "The tasks, with commas between them."),
        ("view" = Option<String>, Query, description = "As without `tasks`.")
    ),
    responses((status = 200, description = "Those of them that are under way."))
)]
pub async fn some_tasks(
    State(state): State<AppState>,
    Path(ids): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&state, (What::Tasks, Some(&ids)), (&uri, &query), &body).await
}
