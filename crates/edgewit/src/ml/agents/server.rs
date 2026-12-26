//! The MCP server (ADR 0352): `_plugins/_ml/mcp`, where programs outside Edgewit list and use the tools that it serves, each
//! with the rights of whoever is signed in there.

use std::collections::BTreeMap;

use axum::{
    Extension,
    body::Bytes,
    extract::{Query, State},
    http::{StatusCode, Uri},
    response::{IntoResponse as _, Response},
};
use edgewit_agents::{
    call,
    catalog::{self, Offer},
    fault::Fault,
    mcp::{self, Wish},
};
use edgewit_ml::{
    Refusal, agent,
    registry::{At, Registry},
    served::Served,
};
use serde_json::{Map, Value, json};

use super::run::Run;
use crate::{
    error::OpenSearchError,
    ml::{Params, checked, parse, settings, store},
    node::Node,
    render,
    security::Caller,
    state::AppState,
};

/// Refuses a request while the cluster has no MCP server.
fn check_on(node: &Node) -> Result<(), Refusal> {
    if node.settings.is_on(settings::MCP) {
        return Ok(());
    }
    Err(Refusal {
        kind: "exception",
        ..Refusal::status(
            500,
            format!(
                "The MCP server is not enabled. To enable, please update the setting {}",
                settings::MCP
            ),
        )
    })
}

/// `tool` as a program is told about it.
fn offer(tool: &Served) -> Result<Offer, Refusal> {
    let entry = catalog::find(&tool.kind);
    let entry = entry.ok_or_else(|| Refusal::bad("Tool type not found"))?;
    Ok(Offer::new(&tool.tool()?, entry, &BTreeMap::new()))
}

/// What `tool` brings when it is given `arguments`.
async fn used(run: &Run, tool: &Served, arguments: Map<String, Value>) -> Result<String, Fault> {
    let given = agent::given(&json!({"parameters": arguments}))?;
    let tool = tool.tool()?;
    let made = call::of_request(&tool, &given);
    let mut own = made.clone();
    let output = Box::pin(run.tool(&tool, &made, &mut own, 0)).await?;
    Ok(output.filtered(&made).text())
}

/// Handles `GET /_plugins/_ml/mcp`: 405, because the server never begins to talk by itself.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/mcp",
    responses((status = 405, description = "The server only answers."))
)]
pub async fn listen() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

/// Handles `POST /_plugins/_ml/mcp`: answers a message of the Model Context Protocol.
///
/// # Errors
///
/// 500 while the server is off. All other errors are in the answer, as the protocol has them.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/mcp",
    responses(
        (status = 200, description = "The answer, as JSON-RPC."),
        (status = 202, description = "The message needs none."),
        (status = 500, description = "The server is off.")
    )
)]
pub async fn message(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    check_on(&state.node).map_err(OpenSearchError::from)?;
    let answer = match mcp::read(&body, env!("CARGO_PKG_VERSION")) {
        Wish::Nothing => return Ok(StatusCode::ACCEPTED.into_response()),
        Wish::Answer(answer) => answer,
        Wish::List { id } => {
            let registry = store::read(&state).await?;
            let tools = registry.served.iter().map(|(_, tool)| offer(tool));
            let tools = tools.collect::<Result<Vec<Offer>, _>>();
            mcp::listed(&id, &tools.map_err(OpenSearchError::from)?)
        }
        Wish::Call {
            id,
            name,
            arguments,
        } => {
            let caller = caller.map(|Extension(caller)| caller.0);
            match Run::new(&state, caller).await {
                Ok(run) => match run.registry.served.get(&name) {
                    Some(tool) => {
                        let brought = used(&run, tool, arguments).await;
                        mcp::called(&id, brought.map_err(|fault| fault.reason))
                    }
                    None => mcp::unknown(&id, &name),
                },
                Err(fault) => mcp::called(&id, Err(fault.reason)),
            }
        }
    };
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_ml/mcp/tools/_list`: the tools that are served.
///
/// # Errors
///
/// 500 while the server is off.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/mcp/tools/_list",
    responses(
        (status = 200, description = "The `tools`."),
        (status = 500, description = "The server is off.")
    )
)]
pub async fn list(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    check_on(&state.node).map_err(OpenSearchError::from)?;
    let registry = store::read(&state).await?;
    let tools: Value = registry
        .served
        .iter()
        .map(|(_, tool)| tool.show())
        .collect();
    Ok(render::json(&json!({"tools": tools}), pretty))
}

/// Changes the tools that are served with what `body` says.
async fn change(
    state: &AppState,
    (uri, query): (&Uri, &Params),
    body: &Bytes,
    change: fn(&mut Registry, &Value, At) -> Result<Value, Refusal>,
) -> Result<Response, Response> {
    let pretty = checked(uri, query, &[])?;
    check_on(&state.node).map_err(OpenSearchError::from)?;
    let body = parse(body, "request body is required")?;
    let answer = store::change(state, move |registry, at| change(registry, &body, at)).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_plugins/_ml/mcp/tools/_register`: serves more tools.
///
/// # Errors
///
/// 400 for a tool that cannot be used, or whose name is taken.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/mcp/tools/_register",
    responses(
        (status = 200, description = "They are served."),
        (status = 400, description = "One of them cannot be used."),
        (status = 500, description = "The server is off.")
    )
)]
pub async fn register(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    change(&state, (&uri, &query), &body, |registry, body, at| {
        registry.serve(body, &|name| catalog::find(name).is_some(), at)
    })
    .await
}

/// Handles `POST /_plugins/_ml/mcp/tools/_update`: changes tools that are served.
///
/// # Errors
///
/// 400 for a change that cannot be used, 500 for a tool that is not served.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/mcp/tools/_update",
    responses(
        (status = 200, description = "They were changed."),
        (status = 400, description = "A change cannot be used."),
        (status = 500, description = "The server is off, or one of the tools is not there.")
    )
)]
pub async fn update(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    change(&state, (&uri, &query), &body, Registry::update_served).await
}

/// Handles `POST /_plugins/_ml/mcp/tools/_remove`: serves tools no longer. The body is a list of their names.
///
/// # Errors
///
/// 500 for a tool that is not served.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/mcp/tools/_remove",
    responses(
        (status = 200, description = "They are gone."),
        (status = 400, description = "The body has no names."),
        (status = 500, description = "The server is off, or one of the tools is not there.")
    )
)]
pub async fn remove(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    change(&state, (&uri, &query), &body, Registry::remove_served).await
}
