//! The API of the messages of a conversation: `_plugins/_ml/memory/{id}/messages` and `_plugins/_ml/memory/message/{id}`. A
//! message is a question and its answer, and can have traces, the steps that led to the answer.

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use serde_json::{Map, Value, json};

use super::{MESSAGES, Memory, Page, missing, opened, text, texts};
use crate::{
    error::OpenSearchError,
    ml::{Params, parse},
    render,
    security::Caller,
    state::AppState,
};

const PAGE: [&str; 2] = ["max_results", "next_token"];

/// The texts of a message, one of which there has to be when there is no `additional_info`.
const TEXTS: [&str; 4] = ["input", "prompt_template", "response", "origin"];

/// What only a trace has.
const TRACE: [&str; 2] = ["parent_message_id", "trace_number"];

const EMPTY: &str = "At least one of the following parameters must be non-empty: input, prompt_template, response, \
                     origin, additional_info";

/// The message in `body`.
fn message(body: Value) -> Result<Map<String, Value>, OpenSearchError> {
    let wrong = |what: String| OpenSearchError::illegal_argument(what);
    let Value::Object(body) = body else {
        return Err(wrong("a message must be an object".to_owned()));
    };
    let mut message = Map::new();
    let mut is_empty = true;
    for (name, value) in body.into_iter().filter(|(_, value)| !value.is_null()) {
        let value = match name.as_str() {
            "additional_info" => {
                let info = texts(&name, value)?;
                if info.as_object().is_some_and(Map::is_empty) {
                    continue;
                }
                is_empty = false;
                info
            }
            "trace_number" if value.is_i64() => value,
            "trace_number" => return Err(wrong("Integer value passed as String".to_owned())),
            "parent_message_id" => {
                let id = text(value).ok_or_else(|| wrong(format!("[{name}] must be a text")))?;
                id.into()
            }
            name if TEXTS.contains(&name) => {
                let said = text(value).ok_or_else(|| wrong(format!("[{name}] must be a text")))?;
                if said.trim().is_empty() {
                    continue;
                }
                is_empty = false;
                said.into()
            }
            _ => continue,
        };
        message.insert(name, value);
    }
    if is_empty {
        return Err(wrong(EMPTY.to_owned()));
    }
    // A step has a place and an answer that it led to.
    if TRACE.iter().any(|name| !message.contains_key(*name)) {
        message.retain(|name, _| !TRACE.contains(&name.as_str()));
    }
    Ok(message)
}

/// The message `id` as the API shows it: without what it does not have.
fn shown((id, mut message): (String, Value)) -> Value {
    if let Value::Object(fields) = &mut message {
        fields.retain(|_, value| !value.is_null());
        fields.insert("message_id".to_owned(), id.into());
    }
    message
}

impl Memory {
    /// The message `id`, of a conversation that the user may see.
    pub(super) async fn message(&self, id: &str) -> Result<Value, OpenSearchError> {
        let found = self.document(MESSAGES, id).await?;
        let found = found.ok_or_else(|| missing("Message", id))?;
        let within = found["memory_id"].as_str().unwrap_or_default();
        self.conversation(within).await?;
        Ok(found)
    }
}

/// Handles `POST /_plugins/_ml/memory/{id}/messages`: adds a message to a conversation.
///
/// # Errors
///
/// 400 for a message that says nothing, 404 without the conversation, 401 when somebody else began it.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory/{id}/messages",
    params(("id" = String, Path, description = "The conversation.")),
    responses(
        (status = 200, description = "Its `message_id`."),
        (status = 400, description = "It cannot be used."),
        (status = 401, description = "It is the conversation of somebody else."),
        (status = 404, description = "No such conversation.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let (memory, pretty) = opened(&state, caller.as_ref(), (&uri, &query, &[]))?;
    let message = message(parse(&body, "request body is required")?)?;
    let id = memory.remember(&id, message).await?;
    Ok(render::json(&json!({"message_id": id}), pretty))
}

/// Handles `GET /_plugins/_ml/memory/{id}/messages`: the messages of a conversation, the oldest first.
///
/// # Errors
///
/// 400 for a page that there cannot be, 404 without the conversation, 401 when somebody else began it.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/memory/{id}/messages",
    params(
        ("id" = String, Path, description = "The conversation."),
        ("max_results" = Option<u32>, Query, description = "How many, 10 when it is not given."),
        ("next_token" = Option<u32>, Query, description = "Where to begin: the `next_token` of the page before."),
    ),
    responses(
        (status = 200, description = "The `messages`, and a `next_token` when there may be more."),
        (status = 401, description = "It is the conversation of somebody else."),
        (status = 404, description = "No such conversation.")
    )
)]
pub async fn list(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let (memory, pretty) = opened(&state, caller.as_ref(), (&uri, &query, &PAGE))?;
    let page = Page::of(
        &query,
        "The number of interactions to retrieve must be positive",
    )?;
    memory.conversation(&id).await?;
    let which = (Memory::said(&id), json!({"create_time": "asc"}));
    let found = memory.hits(MESSAGES, which, page).await;
    let found = found.map_err(OpenSearchError::from)?;
    let found = found.into_iter().map(shown).collect();
    Ok(render::json(&page.answer("messages", found), pretty))
}

/// Handles `GET /_plugins/_ml/memory/message/{id}`: a message.
///
/// # Errors
///
/// 404 without it, 401 when it is in the conversation of somebody else.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/memory/message/{id}",
    params(("id" = String, Path, description = "The message.")),
    responses(
        (status = 200, description = "The message."),
        (status = 401, description = "It is in the conversation of somebody else."),
        (status = 404, description = "No such message.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let (memory, pretty) = opened(&state, caller.as_ref(), (&uri, &query, &[]))?;
    let found = memory.message(&id).await?;
    Ok(render::json(&shown((id, found)), pretty))
}

/// Handles `PUT /_plugins/_ml/memory/message/{id}`: changes the `response` or the `additional_info` of a message.
///
/// # Errors
///
/// 400 for a change that cannot be used, 404 without the message, 401 when it is in the conversation of somebody else.
#[utoipa::path(
    put,
    path = "/_plugins/_ml/memory/message/{id}",
    params(("id" = String, Path, description = "The message.")),
    responses(
        (status = 200, description = "It was changed."),
        (status = 400, description = "It cannot be used."),
        (status = 401, description = "It is in the conversation of somebody else."),
        (status = 404, description = "No such message.")
    )
)]
pub async fn update(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let (memory, pretty) = opened(&state, caller.as_ref(), (&uri, &query, &[]))?;
    let mut body = parse(&body, "Failed to update interaction: Request body is empty")?;
    let mut part = Map::new();
    if let Some(info) = body
        .get_mut("additional_info")
        .filter(|info| !info.is_null())
    {
        let info = texts("additional_info", info.take())?;
        part.insert("additional_info".to_owned(), info);
    }
    if let Some(response) = body.get_mut("response").filter(|said| !said.is_null()) {
        let said = text(response.take());
        let said =
            said.ok_or_else(|| OpenSearchError::illegal_argument("[response] must be a text"))?;
        part.insert("response".to_owned(), said.into());
    }
    memory.message(&id).await?;
    let changed = memory.change(MESSAGES, &id, part).await;
    Ok(render::json(
        &changed.map_err(OpenSearchError::from)?,
        pretty,
    ))
}

/// Handles `GET /_plugins/_ml/memory/message/{id}/traces`: the steps that led to an answer, the first one first.
///
/// # Errors
///
/// 400 for a page that there cannot be, 404 without the message, 401 when it is in the conversation of somebody else.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/memory/message/{id}/traces",
    params(
        ("id" = String, Path, description = "The message."),
        ("max_results" = Option<u32>, Query, description = "How many, 10 when it is not given."),
        ("next_token" = Option<u32>, Query, description = "Where to begin: the `next_token` of the page before."),
    ),
    responses(
        (status = 200, description = "The `traces`, and a `next_token` when there may be more."),
        (status = 401, description = "It is in the conversation of somebody else."),
        (status = 404, description = "No such message.")
    )
)]
pub async fn traces(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let (memory, pretty) = opened(&state, caller.as_ref(), (&uri, &query, &PAGE))?;
    let page = Page::of(&query, "The number of traces to retrieve must be positive")?;
    let message = memory.message(&id).await?;
    let steps = json!({"bool": {"filter": [
        {"term": {"parent_message_id": id}}, {"term": {"memory_id": message["memory_id"]}},
        {"exists": {"field": "trace_number"}},
    ]}});
    let which = (steps, json!({"trace_number": "asc"}));
    let found = memory.hits(MESSAGES, which, page).await;
    let found = found.map_err(OpenSearchError::from)?;
    let found = found.into_iter().map(shown).collect();
    Ok(render::json(&page.answer("traces", found), pretty))
}

/// Handles `GET /_plugins/_ml/memory/{id}/_search`: a search of the messages of a conversation.
///
/// # Errors
///
/// Those of a search, 404 without the conversation, 401 when somebody else began it.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/memory/{id}/_search",
    params(("id" = String, Path, description = "The conversation.")),
    responses(
        (status = 200, description = "What the search found."),
        (status = 401, description = "It is the conversation of somebody else."),
        (status = 404, description = "No such conversation.")
    )
)]
pub async fn search(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let (memory, pretty) = opened(&state, caller.as_ref(), (&uri, &query, &[]))?;
    let body = parse(&body, super::NO_SEARCH)?;
    memory.conversation(&id).await?;
    let within = (MESSAGES, Some(json!({"term": {"memory_id": id}})));
    let found = memory.search(&state.node, within, body).await?;
    Ok(render::json(&found, pretty))
}

/// Handles `POST /_plugins/_ml/memory/{id}/_search`: the search of `GET`.
///
/// # Errors
///
/// Those of a search, 404 without the conversation, 401 when somebody else began it.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory/{id}/_search",
    params(("id" = String, Path, description = "The conversation.")),
    responses(
        (status = 200, description = "What the search found."),
        (status = 401, description = "It is the conversation of somebody else."),
        (status = 404, description = "No such conversation.")
    )
)]
pub async fn search_post(
    state: State<AppState>,
    caller: Option<Extension<Caller>>,
    id: Path<String>,
    uri: Uri,
    query: Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    search(state, caller, id, uri, query, body).await
}
