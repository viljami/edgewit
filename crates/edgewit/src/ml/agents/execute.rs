//! Running agents and tools: `_plugins/_ml/agents/{id}/_execute` and `_plugins/_ml/tools/_execute/{name}`.

use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::{IntoResponse as _, Response},
};
use edgewit_agents::{catalog, fault::Fault, output};
use edgewit_ml::{
    Refusal,
    agent::{self, Tool},
};
use serde_json::{Map, Value, json};

use super::{
    check_on,
    run::{Asked, Run},
};
use crate::{
    error::OpenSearchError,
    ml::{Params, checked, local::jobs, parse, store},
    params, render,
    security::Caller,
    state::AppState,
};

/// The answer of an agent that failed.
pub(super) fn failed(fault: &Fault, pretty: bool) -> Response {
    let status = StatusCode::from_u16(fault.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = render::json(&fault.body(), pretty).into_response();
    *response.status_mut() = status;
    response
}

/// Handles `POST /_plugins/_ml/agents/{id}/_execute`: runs an agent. With `async=true` it goes on after the answer, which has
/// the `task_id` of the task that will have the answer of the agent.
///
/// # Errors
///
/// 400 for a request that the agent cannot answer, 404 without it, and what its tools and its model answer when they fail.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/agents/{id}/_execute",
    params(
        ("id" = String, Path, description = "The agent."),
        ("async" = Option<bool>, Query, description = "Whether to answer at once, with a task."),
    ),
    responses(
        (status = 200, description = "What the agent answers, or its `task_id`."),
        (status = 400, description = "It cannot be answered."),
        (status = 404, description = "No such agent."),
        (status = 500, description = "The model or a tool failed.")
    )
)]
pub async fn agent(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["async"])?;
    check_on(&state.node).map_err(OpenSearchError::from)?;
    let body = parse(&body, "request body is required")?;
    let is_async = params::last(&query, "async").is_some_and(|text| text == "true");
    let refused = |fault: Fault| failed(&fault, pretty);
    let given = agent::given(&body).map_err(|refusal| refused(refusal.into()))?;
    let caller = caller.map(|Extension(caller)| caller.0);
    let run = Run::new(&state, caller).await.map_err(refused)?;
    let asked = Box::pin(run.begin(&id, given, 0)).await.map_err(refused)?;
    if is_async {
        let begun = later(&state, run, asked).await?;
        return Ok(render::json(&begun, pretty));
    }
    let counts = &state.node.ml.counts;
    let parts = {
        let _running = counts.begin();
        Box::pin(run.finish(asked)).await
    };
    counts.count("agent", None, "execute", parts.is_err());
    Ok(render::json(
        &output::answer(&parts.map_err(refused)?),
        pretty,
    ))
}

/// Runs an agent beside the requests, and answers with its task.
async fn later(state: &AppState, run: Run, asked: Asked) -> Result<Value, OpenSearchError> {
    let place = asked.place();
    let kept = place.clone().unwrap_or_default();
    let task = jobs::begin_later(state, move |registry, at| {
        Ok(((), registry.begin_agent(kept, at)?))
    });
    let ((), task) = task.await?;
    let mut answer = json!({"task_id": task, "status": "RUNNING"});
    if let Some(place) = place {
        answer["response"] = place.into();
    }
    let state = state.clone();
    tokio::spawn(async move {
        let done = run.finish(asked).await;
        let counts = &state.node.ml.counts;
        counts.count("agent", None, "execute", done.is_err());
        let done = done.map_err(|fault| fault.reason).map(|parts| {
            let Value::Object(answer) = output::answer(&parts) else {
                return Map::new();
            };
            answer
        });
        let id = task.clone();
        let noted = store::change_later(&state, move |registry, at| {
            registry.end_agent(&id, done, at);
            Ok(())
        });
        if let Err(err) = noted.await {
            tracing::warn!("the answer of an agent was not kept: {}", err.reason());
        }
        jobs::over(&state, &task);
    });
    Ok(answer)
}

/// Handles `POST /_plugins/_ml/tools/_execute/{name}`: runs a tool without an agent.
///
/// # Errors
///
/// 400 for a tool that there is not, or a request that it cannot answer.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/tools/_execute/{name}",
    params(("name" = String, Path, description = "The type of the tool.")),
    responses(
        (status = 200, description = "What the tool answers."),
        (status = 400, description = "It cannot be answered."),
        (status = 500, description = "It failed.")
    )
)]
pub async fn tool(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    check_on(&state.node).map_err(OpenSearchError::from)?;
    let body = parse(&body, "request body is required")?;
    let refused = |fault: Fault| failed(&fault, pretty);
    let given = agent::given(&body).map_err(|refusal| refused(refusal.into()))?;
    if catalog::find(&name).is_none() {
        let refusal = Refusal::bad(format!("Tool not found: {name}"));
        return Err(refused(refusal.into()));
    }
    let tool = Tool {
        kind: name,
        ..Tool::default()
    };
    let caller: Option<Arc<_>> = caller.map(|Extension(caller)| caller.0);
    let run = Run::new(&state, caller).await.map_err(refused)?;
    let mut own = given.clone();
    let done = Box::pin(run.tool(&tool, &given, &mut own, 0)).await;
    let counts = &state.node.ml.counts;
    counts.count("tool", None, "execute", done.is_err());
    let parts = done.map_err(refused)?.alone();
    Ok(render::json(&output::answer(&parts), pretty))
}
