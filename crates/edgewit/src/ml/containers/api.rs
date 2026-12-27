//! The API of the containers: `_plugins/_ml/memory_containers`.

use std::collections::BTreeSet;

use axum::{http::Method, response::Response};
use edgewit_agent_memory::{
    access::{owns, usable},
    config::Config,
    container::{self, New},
    index,
    kind::Kind,
};
use edgewit_ml::Refusal;
use serde_json::{Value, json};

use super::{Answer, Ask, Containers, Opened, now, random, relayed, retention};
use crate::{
    error::OpenSearchError,
    internal::Failed,
    ml::{narrow, parse, store},
    params, render,
    sm_jobs::encode,
    state::AppState,
};

const ALL: &str = "delete_all_memories";
const SOME: &str = "delete_memories";

/// Checks that the models of `config` are there and are what they have to be.
async fn check_models(state: &AppState, config: &Config) -> Result<(), OpenSearchError> {
    let registry = store::read(state).await?;
    let kind = |id: &str| {
        let model = registry.found_model(id).ok()?.show();
        model["algorithm"].as_str().map(str::to_owned)
    };
    if let Some(id) = &config.llm {
        let missing = || Refusal::bad(format!("LLM model with ID {id} not found"));
        let kind = kind(id).ok_or_else(missing)?;
        if kind != "REMOTE" {
            let reason = format!("LLM model must be a REMOTE model, found: {kind}");
            return Err(Refusal::bad(reason).into());
        }
    }
    if let Some((id, wanted)) = &config.embedding {
        let missing = || Refusal::bad(format!("Embedding model with ID {id} not found"));
        let kind = kind(id).ok_or_else(missing)?;
        if kind != "REMOTE" && kind != wanted.name() {
            let reason =
                format!("Embedding model must be of type {wanted} or REMOTE, found: {kind}");
            return Err(Refusal::bad(reason).into());
        }
    }
    Ok(())
}

/// Handles `POST /_plugins/_ml/memory_containers/_create`: makes a container for what agents are to remember.
///
/// # Errors
///
/// 400 for a container that cannot be, 409 for an id that another one has.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory_containers/_create",
    responses(
        (status = 200, description = "Its `memory_container_id`."),
        (status = 400, description = "It cannot be."),
        (status = 409, description = "Another container has its id.")
    )
)]
pub async fn create(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let body = ask.read("Request body is required")?;
    let new = New::read(&body, &random).and_then(|mut new| {
        retention::check(&containers.node, &body)?;
        retention::complete(&containers.node, &mut new.config);
        Ok(new)
    });
    let new = new.map_err(OpenSearchError::from)?;
    let id = containers.create(&ask.state, &new).await?;
    let answer = json!({"memory_container_id": id, "status": "created"});
    Ok(render::json(&answer, pretty))
}

impl Containers {
    /// Makes the container `new` with its indices: its id.
    async fn create(&self, state: &AppState, new: &New) -> Result<String, OpenSearchError> {
        let config = &new.config;
        if let Some(why) = edgewit_core::name::broken_rule(&config.prefix) {
            let reason = format!("missing or invalid index prefix [{}] {why}", config.prefix);
            return Err(Refusal::parse(reason).into());
        }
        check_models(state, config).await?;
        let taken = |id: &str| {
            let reason = format!("memory container id '{id}' already exists");
            OpenSearchError::from(Refusal::status(409, reason))
        };
        if let Some(id) = &new.id
            && self.found(id).await?.is_some()
        {
            return Err(taken(id));
        }
        self.shares(config).await?;
        self.prepare_all(config).await?;
        let mapping = json!({
            "settings": {"index.hidden": true, "number_of_shards": 1}, "mappings": index::containers(),
        });
        self.prepare(true, index::CONTAINERS, &mapping).await?;
        let document = new.document(self.user.as_ref(), now());
        let index = index::CONTAINERS;
        let (method, path) = match &new.id {
            Some(id) => (
                Method::PUT,
                format!("/{index}/_create/{}?refresh=true", encode(id)),
            ),
            None => (Method::POST, format!("/{index}/_doc?refresh=true")),
        };
        let kept = self.ask(true, (method, &path), Some(&document)).await;
        match (kept, &new.id) {
            // Somebody else was faster.
            (Err(failed), Some(id)) if failed.status == 409 => Err(taken(id)),
            (kept, _) => Ok(kept?["_id"].as_str().unwrap_or_default().to_owned()),
        }
    }

    /// The container `id`, for somebody who only looks at it.
    pub(super) async fn seen(&self, id: &str) -> Result<Opened, OpenSearchError> {
        let refused =
            "User doesn't have privilege to perform this operation on this memory container";
        self.container(id, refused).await.map_err(|err| {
            if err.status() == 404 {
                let reason = format!(
                    "Failed to find memory container with the provided memory container id: {id}"
                );
                return Refusal::status(404, reason).into();
            }
            err
        })
    }

    /// How many containers have indices that begin with `prefix`.
    async fn count(&self, config: &Config) -> Result<u64, Failed> {
        let path = format!("/{}/_count", index::CONTAINERS);
        let query = json!({"query": {"bool": {"filter": [
            {"term": {"configuration.index_prefix": config.prefix}},
            {"term": {"configuration.use_system_index": config.system}},
        ]}}});
        let found = self.ask(true, (Method::POST, &path), Some(&query)).await?;
        Ok(found["count"].as_u64().unwrap_or_default())
    }
}

/// Handles `GET /_plugins/_ml/memory_containers/{id}`: the container.
///
/// # Errors
///
/// 404 without it, 403 when it is for others.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/memory_containers/{id}",
    params(("id" = String, Path, description = "The container.")),
    responses(
        (status = 200, description = "The container."),
        (status = 403, description = "It is for others."),
        (status = 404, description = "No such container.")
    )
)]
pub async fn get(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let found = containers.seen(ask.part("id")).await?;
    Ok(render::json(&container::show(&found.document), pretty))
}

/// Handles `PUT /_plugins/_ml/memory_containers/{id}`: changes the name, the description, who may use it, its models or its
/// strategies.
///
/// # Errors
///
/// 400 for a change that cannot be, 404 without the container, 403 when it is for others.
#[utoipa::path(
    put,
    path = "/_plugins/_ml/memory_containers/{id}",
    params(("id" = String, Path, description = "The container.")),
    responses(
        (status = 200, description = "It was changed."),
        (status = 400, description = "It cannot be changed so."),
        (status = 403, description = "It is for others."),
        (status = 404, description = "No such container.")
    )
)]
pub async fn update(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let body = ask.read("Update memory container request has empty body")?;
    retention::check(&containers.node, &body).map_err(OpenSearchError::from)?;
    let id = ask.part("id");
    let refused = "User doesn't have permissions to update memories in this container";
    let found = containers.container(id, refused).await?;
    let changed = container::change(&found.document, &body, now(), &random);
    let (part, config) = changed.map_err(OpenSearchError::from)?;
    if let Some(config) = config.filter(|config| !config.strategies.is_empty())
        && found.config.strategies.is_empty()
    {
        check_models(&ask.state, &config).await?;
        containers.shares(&config).await?;
        let made = containers.prepare_all(&config).await;
        made.map_err(OpenSearchError::from)?;
    }
    let path = format!(
        "/{}/_update/{}?refresh=true&retry_on_conflict=3",
        index::CONTAINERS,
        encode(id)
    );
    let part = json!({"doc": part});
    let changed = containers.ask(true, (Method::POST, &path), Some(&part));
    let changed = changed.await.map_err(OpenSearchError::from)?;
    Ok(render::json(&changed, pretty))
}

/// The kinds of memories that `ask` deletes with their container.
fn doomed(ask: &Ask) -> Result<Vec<Kind>, OpenSearchError> {
    let mut names = BTreeSet::new();
    let mut all = false;
    let flag = |text: &str| match text {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(OpenSearchError::illegal_argument(format!(
            "Failed to parse value [{other}] as only [true] or [false] are allowed."
        ))),
    };
    if !ask.body.is_empty() {
        let body = parse(&ask.body, "")?;
        all = body[ALL].as_bool().unwrap_or_default();
        let some = body[SOME].as_array().into_iter().flatten();
        names.extend(some.filter_map(|name| name.as_str().map(str::to_owned)));
    }
    if let Some(text) = params::last(&ask.query, ALL) {
        all = flag(text)?;
    }
    if let Some(text) = params::last(&ask.query, SOME) {
        names.extend(text.split(',').map(|name| name.trim().to_owned()));
    }
    let kinds = names.iter().map(|name| Kind::parse(name));
    let kinds = kinds.collect::<Result<Vec<_>, _>>()?;
    Ok(if all { Kind::ALL.to_vec() } else { kinds })
}

/// Handles `DELETE /_plugins/_ml/memory_containers/{id}`: removes the container, and with `delete_all_memories` or
/// `delete_memories` the indices with its memories.
///
/// # Errors
///
/// 404 without it, 403 when somebody else made it, 409 when others have their memories in the same indices.
#[utoipa::path(
    delete,
    path = "/_plugins/_ml/memory_containers/{id}",
    params(
        ("id" = String, Path, description = "The container."),
        ("delete_all_memories" = Option<bool>, Query, description = "Whether its memories go, too."),
        ("delete_memories" = Option<String>, Query, description = "The kinds of memories that go, such as `sessions,working`."),
    ),
    responses(
        (status = 200, description = "It is gone."),
        (status = 403, description = "Somebody else made it."),
        (status = 404, description = "No such container."),
        (status = 409, description = "Other containers have their memories in the same indices.")
    )
)]
pub async fn delete(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[ALL, SOME])?;
    let doomed = doomed(&ask)?;
    let id = ask.part("id");
    let refused = "Only container owner can delete container";
    let found = containers.container(id, refused).await?;
    let user = containers.user.as_ref();
    if !owns(user, &found.document["owner"]["name"]) {
        return Err(OpenSearchError::from(Refusal::status(403, refused)).into());
    }
    let config = &found.config;
    if !doomed.is_empty() {
        let count = containers.count(config).await;
        if count.map_err(OpenSearchError::from)? > 1 {
            let reason = format!(
                "Cannot delete memory indices as multiple containers share the index prefix '{}'. Please delete the container without index deletion, or use delete_by_query API for data cleanup.",
                config.prefix
            );
            return Err(OpenSearchError::from(Refusal::status(409, reason)).into());
        }
    }
    let path = format!("/{}/_doc/{}?refresh=true", index::CONTAINERS, encode(id));
    let deleted = containers.ask(true, (Method::DELETE, &path), None).await;
    let deleted = deleted.map_err(OpenSearchError::from)?;
    for index in doomed.into_iter().filter_map(|kind| config.index(kind)) {
        let path = format!("/{index}");
        let gone = containers.ask(config.system, (Method::DELETE, &path), None);
        match gone.await {
            Err(failed) if failed.status != 404 => {
                return Err(OpenSearchError::from(failed).into());
            }
            _ => {}
        }
    }
    Ok(render::json(&deleted, pretty))
}

/// Handles `GET /_plugins/_ml/memory_containers/_search`: a search of the containers.
///
/// # Errors
///
/// Those of a search.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/memory_containers/_search",
    responses((status = 200, description = "What the search found."))
)]
pub async fn search(ask: Ask) -> Answer {
    let (containers, pretty) = ask.open(&[])?;
    let body = parse(&ask.body, "request body or source parameter is required")?;
    let own = usable(containers.user.as_ref());
    let node = &containers.node;
    let body: Value = narrow::to(node, "memory containers", body, own)?;
    let path = format!("/{}/_search?ignore_unavailable=true", index::CONTAINERS);
    let found = containers.answer(true, (Method::POST, &path), Some(&body));
    let found = found.await.map_err(OpenSearchError::from)?;
    Ok(relayed(found, pretty))
}

/// Handles `POST /_plugins/_ml/memory_containers/_search`: the search of `GET`.
///
/// # Errors
///
/// Those of a search.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory_containers/_search",
    responses((status = 200, description = "What the search found."))
)]
pub async fn search_post(ask: Ask) -> Result<Response, Response> {
    search(ask).await
}
