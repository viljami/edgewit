//! The searches of facts by meaning: `_semantic_search` and `_hybrid_search`.

use axum::http::Method;
use edgewit_agent_memory::{access::own, config::Config, find, kind::Kind};
use edgewit_ml::Refusal;
use serde_json::{Value, json};

use super::{Answer, Ask, relayed};
use crate::{error::OpenSearchError, internal};

/// How a search becomes one of the index.
type Written = fn(&find::Ask, &Config, &str, Option<Value>) -> Option<Value>;

/// Answers the search `ask`, which `written` writes and which is called `name`.
async fn found(ask: Ask, name: &str, written: Written) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let body = ask.read(&format!("{name} search memories request has empty body"))?;
    let search = find::Ask::read(&body).map_err(OpenSearchError::from)?;
    if let Some(filter) = &search.filter {
        internal::check_reach(&containers.node, &json!({"query": filter}))?;
    }
    let refused = "User doesn't have permissions to search memories in this container";
    let container = containers.container(ask.part("id"), refused).await?;
    let config = &container.config;
    let own = own(containers.user.as_ref());
    let refused = |reason: String| OpenSearchError::from(Refusal::status(400, reason));
    let body = written(&search, config, &container.id, own).ok_or_else(|| {
        refused(format!(
            "This memory container does not have an embedding model configured. {name} search requires a memory container with an embedding model (TEXT_EMBEDDING or SPARSE_ENCODING). Please update the memory container configuration to add an embedding model."
        ))
    })?;
    let index = config.index(Kind::LongTerm).ok_or_else(|| {
        refused(format!(
            "This memory container does not have any memory strategies configured. {name} search requires long-term memories which are created through memory strategies. Please update the memory container configuration to add at least one strategy."
        ))
    })?;
    let path = format!("/{index}/_search");
    let hits = containers.answer(config.system, (Method::POST, &path), Some(&body));
    let hits = hits.await.map_err(OpenSearchError::from)?;
    Ok(relayed(hits, pretty))
}

/// Handles `GET /_plugins/_ml/memory_containers/{id}/memories/long-term/_semantic_search`: the facts that mean the most like
/// the `query`.
///
/// # Errors
///
/// 400 for a search that cannot be, or a container that learns no facts, 404 without it, 403 when it is for others.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/memory_containers/{id}/memories/long-term/_semantic_search",
    params(("id" = String, Path, description = "The container.")),
    responses(
        (status = 200, description = "What the search found."),
        (status = 400, description = "It cannot be searched so."),
        (status = 403, description = "The container is for others."),
        (status = 404, description = "No such container.")
    )
)]
pub async fn semantic(ask: Ask) -> Answer {
    found(ask, "Semantic", find::Ask::semantic).await
}

/// Handles `POST /_plugins/_ml/memory_containers/{id}/memories/long-term/_semantic_search`: the search of `GET`.
///
/// # Errors
///
/// Those of `GET`.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory_containers/{id}/memories/long-term/_semantic_search",
    params(("id" = String, Path, description = "The container.")),
    responses(
        (status = 200, description = "What the search found."),
        (status = 400, description = "It cannot be searched so."),
        (status = 403, description = "The container is for others."),
        (status = 404, description = "No such container.")
    )
)]
pub async fn semantic_post(ask: Ask) -> Answer {
    semantic(ask).await
}

/// Handles `GET /_plugins/_ml/memory_containers/{id}/memories/long-term/_hybrid_search`: the facts that match the words of the
/// `query`, or mean the most like it.
///
/// # Errors
///
/// 400 for a search that cannot be, or a container that learns no facts, 404 without it, 403 when it is for others.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/memory_containers/{id}/memories/long-term/_hybrid_search",
    params(("id" = String, Path, description = "The container.")),
    responses(
        (status = 200, description = "What the search found."),
        (status = 400, description = "It cannot be searched so."),
        (status = 403, description = "The container is for others."),
        (status = 404, description = "No such container.")
    )
)]
pub async fn hybrid(ask: Ask) -> Answer {
    found(ask, "Hybrid", find::Ask::hybrid).await
}

/// Handles `POST /_plugins/_ml/memory_containers/{id}/memories/long-term/_hybrid_search`: the search of `GET`.
///
/// # Errors
///
/// Those of `GET`.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory_containers/{id}/memories/long-term/_hybrid_search",
    params(("id" = String, Path, description = "The container.")),
    responses(
        (status = 200, description = "What the search found."),
        (status = 400, description = "It cannot be searched so."),
        (status = 403, description = "The container is for others."),
        (status = 404, description = "No such container.")
    )
)]
pub async fn hybrid_post(ask: Ask) -> Answer {
    hybrid(ask).await
}
