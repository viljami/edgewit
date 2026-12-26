//! The API of the agents that there are: `_plugins/_ml/agents`.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_ml::{agent::Agent, registry};

use super::check_on;
use crate::{
    error::OpenSearchError,
    ml::{self, Params, Searched, checked, parse, store},
    render,
    state::AppState,
};

/// Handles `POST /_plugins/_ml/agents/_register`: makes an agent.
///
/// # Errors
///
/// 400 for an agent that cannot be used, or whose id is taken.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/agents/_register",
    responses(
        (status = 200, description = "Its `agent_id`."),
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
    check_on(&state.node).map_err(OpenSearchError::from)?;
    let body = parse(&body, "request body is required")?;
    let answer =
        store::change(&state, move |registry, at| registry.create_agent(&body, at)).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_ml/agents/{id}`: the agent.
///
/// # Errors
///
/// 404 without it.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/agents/{id}",
    params(("id" = String, Path, description = "The agent.")),
    responses(
        (status = 200, description = "The agent."),
        (status = 404, description = "No such agent.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    check_on(&state.node).map_err(OpenSearchError::from)?;
    let registry = store::read(&state).await?;
    let found = registry.agent(&id).map_err(OpenSearchError::from)?;
    Ok(render::json(&found.show(), pretty))
}

/// Handles `PUT /_plugins/_ml/agents/{id}`: changes an agent.
///
/// # Errors
///
/// 400 for a change that cannot be used, 404 without the agent.
#[utoipa::path(
    put,
    path = "/_plugins/_ml/agents/{id}",
    params(("id" = String, Path, description = "The agent.")),
    responses(
        (status = 200, description = "It was changed."),
        (status = 400, description = "It cannot be used."),
        (status = 404, description = "No such agent.")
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
    check_on(&state.node).map_err(OpenSearchError::from)?;
    let body = parse(&body, "request body is required")?;
    let answer = store::change(&state, move |registry, at| {
        registry.update_agent(&id, &body, at)
    })
    .await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `DELETE /_plugins/_ml/agents/{id}`: removes an agent.
///
/// # Errors
///
/// 404 without it.
#[utoipa::path(
    delete,
    path = "/_plugins/_ml/agents/{id}",
    params(("id" = String, Path, description = "The agent.")),
    responses(
        (status = 200, description = "It is gone."),
        (status = 404, description = "No such agent.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    check_on(&state.node).map_err(OpenSearchError::from)?;
    let answer = store::change(&state, move |registry, _| registry.delete_agent(&id)).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_ml/agents/_search`: searches the agents.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/agents/_search",
    responses(
        (status = 200, description = "The agents that match."),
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
    check_on(&state.node).map_err(OpenSearchError::from)?;
    let registry = store::read(&state).await?;
    let searched = Searched {
        what: "agents",
        index: registry::AGENTS,
        table: &registry.agents,
        show: Agent::show,
    };
    Ok(ml::search(&body, &searched, pretty)?)
}

/// Handles `POST /_plugins/_ml/agents/_search`: the search of `GET`.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/agents/_search",
    responses(
        (status = 200, description = "The agents that match."),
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
