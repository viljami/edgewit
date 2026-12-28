//! The API of the models: `_plugins/_ml/models`. They are called in [`super::predict`].

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_ml::{
    Refusal,
    model::{Model, Source},
    registry::{self, At, Registry},
};
use serde_json::{Map, Value, json};

pub mod chunks;
pub mod old;

use super::{
    Params, Searched, checked,
    local::{chunks as sent, jobs},
    parse, store, trust,
};
use crate::{error::OpenSearchError, params, render, state::AppState};

/// What the counts call models behind connectors.
const REMOTE: &str = "REMOTE";

/// Handles `POST /_plugins/_ml/models/_register`: registers a model behind a connector, or one that runs inside Edgewit,
/// and deploys it with `deploy`.
///
/// # Errors
///
/// 400 for a model that cannot be used, 404 without its connector.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/_register",
    responses(
        (status = 200, description = "Its `model_id`, and the task that is done. A model that runs inside Edgewit gets its id when the task is completed."),
        (status = 400, description = "It cannot be used."),
        (status = 404, description = "Its connector is not there.")
    )
)]
pub async fn register(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["deploy"])?;
    let deploy = params::boolean(&query, "deploy")?.unwrap_or(false);
    let body = parse(&body, "request body is required")?;
    if jobs::is_local(&body) {
        let answer = jobs::register(&state, &body, deploy).await?;
        return Ok(render::json(&answer, pretty));
    }
    let trust = trust(&state);
    let answer = store::change(&state, move |registry, at| {
        registry.register(&body, deploy, at, &trust)
    })
    .await?;
    let counts = &state.node.ml.counts;
    counts.count(REMOTE, None, "register", false);
    if deploy {
        counts.count(REMOTE, answer["model_id"].as_str(), "deploy", false);
    }
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_ml/models/{id}`: the model.
///
/// # Errors
///
/// 404 without it.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/models/{id}",
    params(("id" = String, Path, description = "The model.")),
    responses(
        (status = 200, description = "The model."),
        (status = 404, description = "No such model.")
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
    let found = registry.found_model(&id).map_err(OpenSearchError::from)?;
    Ok(render::json(&found.show(), pretty))
}

/// Handles `PUT /_plugins/_ml/models/{id}`: changes a model.
///
/// # Errors
///
/// 400 for a change that cannot be used, 404 without the model.
#[utoipa::path(
    put,
    path = "/_plugins/_ml/models/{id}",
    params(("id" = String, Path, description = "The model.")),
    responses(
        (status = 200, description = "It was changed."),
        (status = 400, description = "It cannot be used."),
        (status = 404, description = "No such model.")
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
    let body = parse(&body, "Update model request has empty body")?;
    let trust = trust(&state);
    let answer = store::change(&state, move |registry, at| {
        registry.update_model(&id, &body, at, &trust)
    })
    .await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `DELETE /_plugins/_ml/models/{id}`: removes a model that is not deployed.
///
/// # Errors
///
/// 400 while it is deployed, 404 without it.
#[utoipa::path(
    delete,
    path = "/_plugins/_ml/models/{id}",
    params(("id" = String, Path, description = "The model.")),
    responses(
        (status = 200, description = "It is gone."),
        (status = 400, description = "It is deployed."),
        (status = 404, description = "No such model.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let gone = id.clone();
    let (answer, was_sent) = store::change(&state, move |registry, _| {
        let content = registry.models.get(&id).map(|model| &model.source);
        let was_sent =
            matches!(content, Some(Source::Content(content)) if content.total_chunks.is_some());
        Ok((registry.delete_model(&id)?, was_sent))
    })
    .await?;
    tokio::spawn(async move {
        jobs::tidy(&state).await;
        if was_sent {
            sent::forget(&state.node, &gone).await;
        }
    });
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_plugins/_ml/models/{id}/_deploy`: lets a model be called.
///
/// # Errors
///
/// 404 without the model.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/{id}/_deploy",
    params(("id" = String, Path, description = "The model.")),
    responses(
        (status = 200, description = "The task, which is done for a model behind a connector."),
        (status = 404, description = "No such model.")
    )
)]
pub async fn deploy(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let answer = if jobs::runs_here(&state, &id).await? {
        jobs::deploy(&state, id).await?
    } else {
        let wanted = id.clone();
        let answer = store::change(&state, move |registry, at| registry.deploy(&wanted, at));
        let answer = answer.await?;
        let counts = &state.node.ml.counts;
        counts.count(REMOTE, Some(&id), "deploy", false);
        answer
    };
    Ok(render::json(&answer, pretty))
}

/// Undeploys models as `change` says, and counts those that were deployed.
async fn undeployed(
    state: &AppState,
    change: impl FnOnce(&mut Registry, At) -> Result<Value, Refusal> + Send + 'static,
) -> Result<Value, OpenSearchError> {
    let (answer, gone) = store::change(state, move |registry, at| {
        let answer = change(registry, at)?;
        let nodes = answer.as_object().into_iter().flat_map(Map::values);
        let models = nodes.filter_map(|node| node["stats"].as_object()).flatten();
        let gone = models.filter(|(_, result)| *result == "undeployed");
        let gone: Vec<_> = gone
            .filter_map(|(id, _)| Some((registry.models.get(id)?.algorithm(), id.clone())))
            .collect();
        Ok((answer, gone))
    })
    .await?;
    for (algorithm, id) in gone {
        let counts = &state.node.ml.counts;
        counts.count(algorithm, Some(&id), "undeploy", false);
    }
    Ok(answer)
}

/// Handles `POST /_plugins/_ml/models/{id}/_undeploy`: stops the calls of a model.
///
/// # Errors
///
/// 404 without the model.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/{id}/_undeploy",
    params(("id" = String, Path, description = "The model.")),
    responses(
        (status = 200, description = "What became of it, by node."),
        (status = 404, description = "No such model.")
    )
)]
pub async fn undeploy(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let answer = undeployed(&state, move |registry, at| registry.undeploy(&id, at)).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_plugins/_ml/models/_undeploy`: stops the calls of the models in `model_ids`.
///
/// # Errors
///
/// 400 without models.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/_undeploy",
    responses(
        (status = 200, description = "What became of each, by node."),
        (status = 400, description = "It names no model.")
    )
)]
pub async fn undeploy_many(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let body = if body.is_empty() {
        json!({})
    } else {
        parse(&body, "")?
    };
    let answer = undeployed(&state, move |registry, at| {
        registry.undeploy_listed(&body, at)
    })
    .await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_ml/models/_search`: searches the models.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/models/_search",
    responses(
        (status = 200, description = "The models that match."),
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
        what: "models",
        index: registry::MODELS,
        table: &registry.models,
        show: Model::show,
    };
    Ok(super::search(&body, &searched, pretty)?)
}

/// Handles `POST /_plugins/_ml/models/_search`: the search of `GET`.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/_search",
    responses(
        (status = 200, description = "The models that match."),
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
