//! The API of the memories in a container: `_plugins/_ml/memory_containers/{id}/memories`.

use axum::http::Method;
use edgewit_agent_memory::{CONTAINER, access::own, change, entry::Entry};
use edgewit_core::error::IndexError;
use edgewit_ml::Refusal;
use serde_json::{Value, json};

use super::{Answer, Ask, Containers, now, relayed};
use crate::{
    error::OpenSearchError,
    ml::{narrow, settings},
    render,
    sm_jobs::encode,
};

/// Handles `POST /_plugins/_ml/memory_containers/{id}/memories`: adds what was said, or data. With `infer` the container learns
/// from it after the answer.
///
/// # Errors
///
/// 400 for something that cannot be added, 404 without the container, 403 when it is for others.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory_containers/{id}/memories",
    params(("id" = String, Path, description = "The container.")),
    responses(
        (status = 200, description = "The `working_memory_id` and the `session_id`."),
        (status = 400, description = "It cannot be added."),
        (status = 403, description = "The container is for others."),
        (status = 404, description = "No such container.")
    )
)]
pub async fn add(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let body = ask.read("Add memory request has empty body")?;
    let entry = Entry::read(&body).map_err(OpenSearchError::from)?;
    let refused = "User doesn't have permissions to add memory to this container";
    let found = containers.container(ask.part("id"), refused).await?;
    let added = Box::pin(containers.add(found, entry)).await?;
    Ok(render::json(&added, pretty))
}

/// Handles `GET /_plugins/_ml/memory_containers/{id}/memories/{type}/{memory_id}`: the memory.
///
/// # Errors
///
/// 404 without it, 403 when it is somebody else's.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/memory_containers/{id}/memories/{type}/{memory_id}",
    params(
        ("id" = String, Path, description = "The container."),
        ("type" = String, Path, description = "`sessions`, `working`, `long-term` or `history`."),
        ("memory_id" = String, Path, description = "The memory."),
    ),
    responses(
        (status = 200, description = "The memory."),
        (status = 403, description = "It is somebody else's."),
        (status = 404, description = "No such memory.")
    )
)]
pub async fn get(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let kind = ask.kind()?;
    let refused = "User doesn't have permissions to get memories in this container";
    let found = containers.container(ask.part("id"), refused).await?;
    let wanted = (kind, ask.part("memory_id"));
    let (_, memory) = containers.memory(&found, wanted, refused).await?;
    Ok(render::json(&change::show(kind, &memory), pretty))
}

/// Handles `PUT /_plugins/_ml/memory_containers/{id}/memories/{type}/{memory_id}`: changes the memory.
///
/// # Errors
///
/// 400 for a change that cannot be, 404 without the memory, 403 when it is somebody else's.
#[utoipa::path(
    put,
    path = "/_plugins/_ml/memory_containers/{id}/memories/{type}/{memory_id}",
    params(
        ("id" = String, Path, description = "The container."),
        ("type" = String, Path, description = "`sessions`, `working` or `long-term`."),
        ("memory_id" = String, Path, description = "The memory."),
    ),
    responses(
        (status = 200, description = "It was changed."),
        (status = 400, description = "It cannot be changed so."),
        (status = 403, description = "It is somebody else's."),
        (status = 404, description = "No such memory.")
    )
)]
pub async fn update(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let (kind, id) = (ask.kind()?, ask.part("memory_id"));
    let body = ask.read("Update memory request has empty body")?;
    let refused = "User doesn't have permissions to update memories in this container";
    let found = containers.container(ask.part("id"), refused).await?;
    let refused = "User doesn't have permissions to update this memory";
    let (index, memory) = containers.memory(&found, (kind, id), refused).await?;
    let expires = containers.node.settings.is_on(settings::RETENTION);
    let memory = change::update(kind, memory, &body, expires, now());
    let memory = memory.map_err(OpenSearchError::from)?;
    let path = format!("/{index}/_doc/{}?refresh=true", encode(id));
    let by_node = found.config.system;
    let changed = containers.answer(by_node, (Method::PUT, &path), Some(&memory));
    let changed = changed.await.map_err(OpenSearchError::from)?;
    Ok(relayed(changed, pretty))
}

/// Handles `DELETE /_plugins/_ml/memory_containers/{id}/memories/{type}/{memory_id}`: forgets the memory.
///
/// # Errors
///
/// 404 without it, 403 when it is somebody else's.
#[utoipa::path(
    delete,
    path = "/_plugins/_ml/memory_containers/{id}/memories/{type}/{memory_id}",
    params(
        ("id" = String, Path, description = "The container."),
        ("type" = String, Path, description = "`sessions`, `working`, `long-term` or `history`."),
        ("memory_id" = String, Path, description = "The memory."),
    ),
    responses(
        (status = 200, description = "It is gone."),
        (status = 403, description = "It is somebody else's."),
        (status = 404, description = "No such memory.")
    )
)]
pub async fn delete(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let (kind, id) = (ask.kind()?, ask.part("memory_id"));
    let refused = "User doesn't have permissions to delete memories in this container";
    let found = containers.container(ask.part("id"), refused).await?;
    let refused = "User doesn't have permissions to delete this memory";
    let (index, _) = containers.memory(&found, (kind, id), refused).await?;
    let path = format!("/{index}/_doc/{}?refresh=true", encode(id));
    let gone = containers.answer(found.config.system, (Method::DELETE, &path), None);
    let gone = gone.await.map_err(OpenSearchError::from)?;
    Ok(relayed(gone, pretty))
}

/// The queries for the memories of the container `id` that the caller may see.
fn within(containers: &Containers, id: &str) -> Vec<Value> {
    let mut queries = vec![json!({"term": {CONTAINER: id}})];
    queries.extend(own(containers.user.as_ref()));
    queries
}

/// Handles `GET /_plugins/_ml/memory_containers/{id}/memories/{type}/_search`: a search of the memories of one kind.
///
/// # Errors
///
/// Those of a search, 404 without the container, 403 when it is for others.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/memory_containers/{id}/memories/{type}/_search",
    params(
        ("id" = String, Path, description = "The container."),
        ("type" = String, Path, description = "`sessions`, `working`, `long-term` or `history`."),
    ),
    responses(
        (status = 200, description = "What the search found."),
        (status = 403, description = "The container is for others."),
        (status = 404, description = "No such container.")
    )
)]
pub async fn search(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let kind = ask.kind()?;
    let body = ask.read("Search memories request has empty body")?;
    let refused = "User doesn't have permissions to search memories in this container";
    let found = containers.container(ask.part("id"), refused).await?;
    let index = found.config.index(kind).ok_or_else(|| off(kind.name()))?;
    let within = within(&containers, &found.id);
    let body = narrow::to(&containers.node, "memories", body, within)?;
    let path = format!("/{index}/_search");
    let hits = containers.answer(found.config.system, (Method::POST, &path), Some(&body));
    let hits = hits.await.map_err(OpenSearchError::from)?;
    Ok(relayed(hits, pretty))
}

/// Why nothing can be found in the memories called `kind`, which the container does not keep.
fn off(kind: &str) -> OpenSearchError {
    let reason = format!("Invalid memory type or memory type is disabled: {kind}");
    Refusal::status(400, reason).into()
}

/// Handles `POST /_plugins/_ml/memory_containers/{id}/memories/{type}/_search`: the search of `GET`.
///
/// # Errors
///
/// Those of a search, 404 without the container, 403 when it is for others.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory_containers/{id}/memories/{type}/_search",
    params(
        ("id" = String, Path, description = "The container."),
        ("type" = String, Path, description = "`sessions`, `working`, `long-term` or `history`."),
    ),
    responses(
        (status = 200, description = "What the search found."),
        (status = 403, description = "The container is for others."),
        (status = 404, description = "No such container.")
    )
)]
pub async fn search_post(ask: Ask) -> Answer {
    search(ask).await
}

/// Handles `POST /_plugins/_ml/memory_containers/{id}/memories/{type}/_delete_by_query`: forgets what the query finds.
///
/// # Errors
///
/// 400 without a query, 404 without the container, 403 when it is for others.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory_containers/{id}/memories/{type}/_delete_by_query",
    params(
        ("id" = String, Path, description = "The container."),
        ("type" = String, Path, description = "`sessions`, `working`, `long-term` or `history`."),
    ),
    responses(
        (status = 200, description = "How many were deleted."),
        (status = 400, description = "There is no query."),
        (status = 403, description = "The container is for others."),
        (status = 404, description = "No such container.")
    )
)]
pub async fn delete_by_query(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let kind = ask.kind()?;
    let missing = || OpenSearchError::from(IndexError::validation("Query is required"));
    let body = ask.read("").map_err(|_| missing())?;
    let query = body.get("query").filter(|query| !query.is_null());
    let query = query.ok_or_else(missing)?;
    let refused = "User doesn't have permissions to delete memories in this container";
    let found = containers.container(ask.part("id"), refused).await?;
    let index = found.config.index(kind).ok_or_else(|| off(kind.name()))?;
    let only = json!({"query": query});
    crate::internal::check_reach(&containers.node, &only)?;
    let filters = within(&containers, &found.id);
    let only = json!({"query": {"bool": {"must": [query], "filter": filters}}});
    let path = format!("/{index}/_delete_by_query?refresh=true");
    let gone = containers.answer(found.config.system, (Method::POST, &path), Some(&only));
    let gone = gone.await.map_err(OpenSearchError::from)?;
    Ok(relayed(gone, pretty))
}
