//! Agents that answer bit by bit (ADR 0375): `_plugins/_ml/agents/{id}/_execute/stream`.

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_agents::fault::Fault;
use edgewit_ml::agent::{self, Kind};

use super::{
    check_on,
    execute::failed,
    run::{Asked, Run},
};
use crate::{
    error::OpenSearchError,
    ml::{
        Params, checked, parse,
        stream::{self, Listener},
    },
    security::Caller,
    state::AppState,
};

/// Handles `POST /_plugins/_ml/agents/{id}/_execute/stream`: runs an agent, whose answer comes as server-sent events: what its
/// model says while it says it, and what its tools bring. An agent whose model does not choose its tools says everything at
/// the end.
///
/// # Errors
///
/// 400 for a request that the agent cannot answer, 404 without it, and 500 while streams or agents are off.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/agents/{id}/_execute/stream",
    params(("id" = String, Path, description = "The agent.")),
    responses(
        (status = 200, description = "What the agent answers, bit by bit."),
        (status = 400, description = "It cannot be answered."),
        (status = 404, description = "No such agent."),
        (status = 500, description = "Nothing is streamed.")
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
    let pretty = checked(&uri, &query, &[])?;
    stream::check_on(&state.node).map_err(OpenSearchError::from)?;
    check_on(&state.node).map_err(OpenSearchError::from)?;
    let body = parse(&body, "request body is required")?;
    let refused = |fault: Fault| failed(&fault, pretty);
    let given = agent::given(&body).map_err(|refusal| refused(refusal.into()))?;
    let caller = caller.map(|Extension(caller)| caller.0);
    let run = Run::new(&state, caller).await.map_err(refused)?;
    run.registry.agent(&id).map_err(OpenSearchError::from)?;
    let mut asked = Box::pin(run.begin(&id, given, 0)).await.map_err(refused)?;
    let (listener, response) = Listener::new();
    asked.listener = Some(listener.clone());
    tokio::spawn(async move {
        let counts = &state.node.ml.counts;
        let _running = counts.begin();
        let done = tell(&run, asked, &listener).await;
        counts.count("agent", None, "execute", done.is_err());
        if let Err(fault) = done {
            let _ = listener.say(&fault.reason, true).await;
        }
    });
    Ok(response)
}

/// Lets `listener` hear the answer to `asked`.
async fn tell(run: &Run, asked: Asked, listener: &Listener) -> Result<(), Fault> {
    let is_heard = asked.agent.kind()? == Kind::Conversational;
    let parts = run.finish(asked).await?;
    if !is_heard {
        listener.show(parts).await?;
    }
    listener.say("", true).await?;
    Ok(())
}
