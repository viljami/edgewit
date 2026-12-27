//! Beginning a conversation in a container before anything is said in it.

use axum::http::{Method, StatusCode};
use edgewit_agent_memory::{SESSION, entry::new_session, kind::Kind};
use edgewit_ml::Refusal;
use serde_json::json;

use super::{Answer, Ask, now};
use crate::{error::OpenSearchError, render, sm_jobs::encode};

/// Handles `POST /_plugins/_ml/memory_containers/{id}/memories/sessions`: begins a conversation, with a `session_id` of its
/// own or a new one.
///
/// # Errors
///
/// 400 without a body or for a container that keeps no conversations, 404 without the container, 403 when it is for others.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory_containers/{id}/memories/sessions",
    params(("id" = String, Path, description = "The container.")),
    responses(
        (status = 200, description = "Its `session_id`, and whether it was `created` or `exists`."),
        (status = 400, description = "There can be none."),
        (status = 403, description = "The container is for others."),
        (status = 404, description = "No such container.")
    )
)]
pub async fn create(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let body = ask.read("Request body is required")?;
    let refused = "User doesn't have permissions to add memory to this container";
    let found = containers.container(ask.part("id"), refused).await?;
    let Some(index) = found.config.index(Kind::Sessions) else {
        let refusal = Refusal::status(400, "Session is disabled for this container");
        return Err(OpenSearchError::from(refusal).into());
    };
    let session = new_session(&body, &found.id, containers.owner(), now());
    let (id, document) = session.map_err(OpenSearchError::from)?;
    let request = match &id {
        Some(id) => (
            Method::PUT,
            format!("/{index}/_create/{}?refresh=true", encode(id)),
        ),
        None => (Method::POST, format!("/{index}/_doc?refresh=true")),
    };
    let by_node = found.config.system;
    let made = containers.answer(by_node, (request.0, &request.1), Some(&document));
    let (status, answer) = made.await.map_err(OpenSearchError::from)?;
    let is_there = status == StatusCode::CONFLICT && id.is_some();
    if !status.is_success() && !is_there {
        let reason = answer["error"]["reason"].as_str().unwrap_or_default();
        let refusal = Refusal::status(status.as_u16(), reason);
        return Err(OpenSearchError::from(refusal).into());
    }
    let id = id.or_else(|| answer["_id"].as_str().map(str::to_owned));
    let status = if is_there { "exists" } else { "created" };
    Ok(render::json(
        &json!({SESSION: id, "status": status}),
        pretty,
    ))
}
