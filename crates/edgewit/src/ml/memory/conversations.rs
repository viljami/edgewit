//! The API of the conversations: `_plugins/_ml/memory`.

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use serde_json::{Map, Value, json};

use super::{CONVERSATIONS, MESSAGES, Memory, Page, opened, timestamp};
use crate::{
    error::OpenSearchError,
    ml::{Params, parse},
    render,
    security::Caller,
    state::AppState,
};

const PAGE: [&str; 2] = ["max_results", "next_token"];

/// What people say about a conversation: the fields of `body` that there are.
fn fields(body: &Value) -> Result<Map<String, Value>, OpenSearchError> {
    let wrong = |what: &str| OpenSearchError::illegal_argument(what);
    let body = body.as_object();
    let body = body.ok_or_else(|| wrong("a conversation must be an object"))?;
    let mut fields = Map::new();
    for (name, value) in body.iter().filter(|(_, value)| !value.is_null()) {
        match (name.as_str(), value) {
            // One without letters is none.
            ("name", Value::String(name)) if name.trim().is_empty() => {}
            ("name" | "application_type", Value::String(_))
            | ("additional_info", Value::Object(_)) => {
                fields.insert(name.clone(), value.clone());
            }
            ("name" | "application_type", _) => {
                return Err(wrong(&format!("[{name}] must be a string")));
            }
            ("additional_info", _) => return Err(wrong("[additional_info] must be an object")),
            _ => {}
        }
    }
    Ok(fields)
}

/// The conversation `id` as the API shows it.
fn shown(id: &str, conversation: &Value) -> Value {
    let mut shown = json!({
        "memory_id": id, "create_time": conversation["create_time"],
        "updated_time": conversation["updated_time"], "name": conversation["name"],
    });
    if let Some(info) = conversation.get("additional_info") {
        shown["additional_info"] = info.clone();
    }
    shown
}

impl Memory {
    /// Begins the `conversation` with these fields: its id.
    ///
    /// # Errors
    ///
    /// It cannot be written.
    pub(crate) async fn begin(
        &self,
        mut conversation: Map<String, Value>,
    ) -> Result<String, OpenSearchError> {
        let now = timestamp();
        conversation.insert("create_time".to_owned(), now.clone());
        conversation.insert("updated_time".to_owned(), now);
        if let Some(user) = &self.user {
            conversation.insert("user".to_owned(), user.as_str().into());
        }
        Ok(self.add(CONVERSATIONS, conversation).await?)
    }

    /// The query for the conversations of the user, if there is one.
    fn own(&self) -> Option<Value> {
        let user = self.user.as_ref()?;
        Some(json!({"term": {"user": user}}))
    }

    async fn forget(&self, id: &str) -> Result<(), OpenSearchError> {
        self.conversation(id).await?;
        let path = format!("/{MESSAGES}/_delete_by_query?conflicts=proceed&refresh=true");
        let messages = json!({"query": {"term": {"memory_id": id}}});
        match self.ask(Method::POST, &path, Some(&messages)).await {
            // Nobody has said anything yet.
            Err(failed) if failed.status == 404 => {}
            deleted => {
                deleted?;
            }
        }
        let path = format!(
            "/{CONVERSATIONS}/_doc/{}?refresh=true",
            crate::sm_jobs::encode(id)
        );
        self.ask(Method::DELETE, &path, None).await?;
        Ok(())
    }
}

/// Handles `POST /_plugins/_ml/memory`: begins a conversation, which can have a `name`, an `application_type` and an
/// `additional_info`.
///
/// # Errors
///
/// 400 for one of them that cannot be used.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory",
    responses(
        (status = 200, description = "Its `memory_id`."),
        (status = 400, description = "It cannot be used.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let (memory, pretty) = opened(&state, caller.as_ref(), (&uri, &query, &[]))?;
    let given = if body.is_empty() {
        Map::new()
    } else {
        fields(&parse(&body, "")?)?
    };
    let id = memory.begin(given).await?;
    Ok(render::json(&json!({"memory_id": id}), pretty))
}

/// Handles `GET /_plugins/_ml/memory`: the conversations, the one that changed last first.
///
/// # Errors
///
/// 400 for a page that there cannot be.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/memory",
    params(
        ("max_results" = Option<u32>, Query, description = "How many, 10 when it is not given."),
        ("next_token" = Option<u32>, Query, description = "Where to begin: the `next_token` of the page before."),
    ),
    responses((status = 200, description = "The `memories`, and a `next_token` when there may be more."))
)]
pub async fn list(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let (memory, pretty) = opened(&state, caller.as_ref(), (&uri, &query, &PAGE))?;
    let page = Page::of(&query, "Can't list 0 or negative conversations")?;
    let own = memory.own().unwrap_or_else(|| json!({"match_all": {}}));
    let newest = json!({"updated_time": "desc"});
    let found = memory.hits(CONVERSATIONS, (own, newest), page).await;
    let found = found.map_err(OpenSearchError::from)?;
    let found = found.iter().map(|(id, found)| shown(id, found)).collect();
    Ok(render::json(&page.answer("memories", found), pretty))
}

/// Handles `GET /_plugins/_ml/memory/{id}`: the conversation.
///
/// # Errors
///
/// 404 without it, 401 when somebody else began it.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/memory/{id}",
    params(("id" = String, Path, description = "The conversation.")),
    responses(
        (status = 200, description = "The conversation."),
        (status = 401, description = "It is the conversation of somebody else."),
        (status = 404, description = "No such conversation.")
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
    let found = memory.conversation(&id).await?;
    Ok(render::json(&shown(&id, &found), pretty))
}

/// Handles `PUT /_plugins/_ml/memory/{id}`: changes the `name`, the `application_type` or the `additional_info`.
///
/// # Errors
///
/// 400 for a change that cannot be used, 404 without the conversation, 401 when somebody else began it.
#[utoipa::path(
    put,
    path = "/_plugins/_ml/memory/{id}",
    params(("id" = String, Path, description = "The conversation.")),
    responses(
        (status = 200, description = "It was changed."),
        (status = 400, description = "It cannot be used."),
        (status = 401, description = "It is the conversation of somebody else."),
        (status = 404, description = "No such conversation.")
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
    let body = parse(
        &body,
        "Failed to update conversation: Request body is empty",
    )?;
    let part = fields(&body)?;
    memory.conversation(&id).await?;
    let changed = memory.change(CONVERSATIONS, &id, part).await;
    Ok(render::json(
        &changed.map_err(OpenSearchError::from)?,
        pretty,
    ))
}

/// Handles `DELETE /_plugins/_ml/memory/{id}`: removes the conversation with all of its messages.
///
/// # Errors
///
/// 404 without it, 401 when somebody else began it.
#[utoipa::path(
    delete,
    path = "/_plugins/_ml/memory/{id}",
    params(("id" = String, Path, description = "The conversation.")),
    responses(
        (status = 200, description = "It is gone."),
        (status = 401, description = "It is the conversation of somebody else."),
        (status = 404, description = "No such conversation.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let (memory, pretty) = opened(&state, caller.as_ref(), (&uri, &query, &[]))?;
    memory.forget(&id).await?;
    Ok(render::json(&json!({"success": true}), pretty))
}

/// Handles `GET /_plugins/_ml/memory/_search`: a search of the conversations.
///
/// # Errors
///
/// Those of a search.
#[utoipa::path(
    get,
    path = "/_plugins/_ml/memory/_search",
    responses((status = 200, description = "What the search found."))
)]
pub async fn search(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let (memory, pretty) = opened(&state, caller.as_ref(), (&uri, &query, &[]))?;
    let body = parse(&body, super::NO_SEARCH)?;
    let within = (CONVERSATIONS, memory.own());
    let found = memory.search(&state.node, within, body).await?;
    Ok(render::json(&found, pretty))
}

/// Handles `POST /_plugins/_ml/memory/_search`: the search of `GET`.
///
/// # Errors
///
/// Those of a search.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/memory/_search",
    responses((status = 200, description = "What the search found."))
)]
pub async fn search_post(
    state: State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    query: Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    search(state, caller, uri, query, body).await
}
