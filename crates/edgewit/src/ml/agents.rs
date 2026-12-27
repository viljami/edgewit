//! Agents (ADR 0351): `_plugins/_ml/agents` and `_plugins/_ml/tools`, as the ML Commons plugin of OpenSearch answers them.
//! What agents do is `edgewit-agents`; here are the API ([`api`], [`execute`], [`list`]), a run of an agent ([`run`], [`plan`]) with
//! its tools ([`tools`]) and what it keeps of the conversation ([`talk`]), and the MCP server, which lends the tools to other
//! programs ([`server`]). Everything that an agent asks goes through the API of the node with the rights of whoever runs it.

pub mod api;
pub mod execute;
pub mod list;
mod plan;
mod run;
pub mod server;
mod talk;
mod tools;

use axum::http::Method;
use edgewit_agents::fault::Fault;
use edgewit_ml::Refusal;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::settings;
use crate::{documented, error::OpenSearchError, internal::Failed, node::Node, state::AppState};

/// The routes.
pub(super) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(documented(&[Method::POST], routes!(api::register)))
        .routes(documented(
            &super::SEARCHED,
            routes!(api::search, api::search_post),
        ))
        .routes(documented(
            &super::ONE,
            routes!(api::get, api::update, api::delete),
        ))
        .routes(documented(&[Method::POST], routes!(execute::agent)))
        .routes(documented(&[Method::POST], routes!(execute::tool)))
        .routes(documented(&[Method::GET], routes!(list::all)))
        .routes(documented(&[Method::GET], routes!(list::one)))
        .routes(documented(
            &super::SEARCHED,
            routes!(server::listen, server::message),
        ))
        .routes(documented(&[Method::GET], routes!(server::list)))
        .routes(documented(&[Method::POST], routes!(server::register)))
        .routes(documented(&[Method::POST], routes!(server::update)))
        .routes(documented(&[Method::POST], routes!(server::remove)))
}

/// Whether a request for `path` runs an agent, which does everything with the rights of its caller.
pub(crate) fn is_run(path: &str) -> bool {
    path.starts_with("/_plugins/_ml/agents/") && path.ends_with("/_execute")
}

/// Refuses a request while the cluster has no agents.
fn check_on(node: &Node) -> Result<(), Refusal> {
    if node.settings.is_on(settings::AGENTS) {
        return Ok(());
    }
    Err(Refusal {
        kind: "illegal_state_exception",
        ..Refusal::status(
            500,
            format!(
                "Agent Framework is currently disabled. To enable it, update the setting \"{}\" to true.",
                settings::AGENTS
            ),
        )
    })
}

impl From<OpenSearchError> for Fault {
    fn from(err: OpenSearchError) -> Self {
        let (kind, reason) = err.said();
        Self {
            status: err.status().as_u16(),
            kind: kind.to_owned(),
            reason: reason.to_owned(),
        }
    }
}

impl From<Failed> for Fault {
    fn from(failed: Failed) -> Self {
        Self {
            status: failed.status,
            kind: "status_exception".to_owned(),
            reason: failed.reason,
        }
    }
}
