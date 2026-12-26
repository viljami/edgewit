//! What was said before (ADR 0350): conversations and their messages, as `_plugins/_ml/memory` of OpenSearch keeps them, in
//! the same two indices. With security on, a conversation is only there for the user who began it. Here is what the node
//! does with them; the API is in [`conversations`] and [`messages`].

mod chat;
pub mod conversations;
pub mod messages;

use axum::{
    Extension, Router,
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{
    date_render,
    error::{ErrorKind, IndexError},
    search::now,
};
use edgewit_notifications::Refusal;
use serde_json::{Map, Value, json};

use super::{Params, checked, settings};
use crate::{
    error::OpenSearchError,
    internal::{self, Failed, send},
    node::Node,
    params,
    security::Caller,
    sm_jobs::encode,
    state::AppState,
};

pub const CONVERSATIONS: &str = ".plugins-ml-memory-meta";
pub const MESSAGES: &str = ".plugins-ml-memory-message";

/// What a search without a body lacks.
const NO_SEARCH: &str = "request body or source parameter is required";

const TIME: &str = "strict_date_time||epoch_millis";

/// The parts of a search that show no more than the documents which its query finds. With security on there are no others:
/// a `global` aggregation, for one, would count what other users said.
const PRIVATE: [&str; 14] = [
    "query",
    "from",
    "size",
    "sort",
    "search_after",
    "track_total_hits",
    "_source",
    "fields",
    "docvalue_fields",
    "stored_fields",
    "highlight",
    "min_score",
    "version",
    "seq_no_primary_term",
];

/// The time now, as the documents have it.
fn timestamp() -> Value {
    date_render::render("strict_date_time", now()).into()
}

fn missing(what: &str, id: &str) -> OpenSearchError {
    let reason = format!("{what} [{id}] not found");
    IndexError::of(ErrorKind::ResourceNotFoundException, reason).into()
}

/// Which of a list is asked for.
#[derive(Debug, Clone, Copy)]
struct Page {
    from: u32,
    size: u32,
}

impl Page {
    /// That of `query`: `next_token` and `max_results`. The other parameters are why it cannot be used.
    fn of(query: &Params, no_size: &'static str) -> Result<Self, OpenSearchError> {
        let number = |name, default: i64| match params::last(query, name) {
            None => Ok(default),
            Some(text) => text.parse().map_err(|_| IndexError::number_format(text)),
        };
        let size = u32::try_from(number("max_results", 10)?).unwrap_or_default();
        if size == 0 {
            return Err(IndexError::validation(no_size).into());
        }
        let from = u32::try_from(number("next_token", 0)?);
        let from =
            from.map_err(|_| IndexError::validation("The starting position must be nonnegative"))?;
        Ok(Self { from, size })
    }

    /// The answer with `found`, which are called `name`, and where the rest begins when there may be more.
    fn answer(self, name: &str, found: Vec<Value>) -> Value {
        let is_full = u32::try_from(found.len()) == Ok(self.size);
        let mut answer = Map::from_iter([(name.to_owned(), found.into())]);
        if is_full {
            let next = u64::from(self.from) + u64::from(self.size);
            answer.insert("next_token".to_owned(), next.into());
        }
        answer.into()
    }
}

/// The conversations that somebody may see.
#[derive(Debug, Clone)]
pub struct Memory {
    api: Router,
    /// Whose they are, when security is on.
    user: Option<String>,
}

impl Memory {
    /// Those of `user`, or all of them for the node itself.
    ///
    /// # Errors
    ///
    /// The cluster has no conversations, or the node starts or stops just now.
    pub fn of(node: &Node, user: Option<&str>) -> Result<Self, OpenSearchError> {
        if !node.settings.is_on(settings::CONVERSATIONS) {
            return Err(OpenSearchError::from(Refusal {
                status: 403,
                kind: "exception",
                reason: format!(
                    "The Conversation Memory feature is not enabled. To enable, please update the setting {}",
                    settings::CONVERSATIONS
                ),
            }));
        }
        Ok(Self {
            api: node.api.get()?,
            user: user.map(str::to_owned),
        })
    }

    async fn ask(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, Failed> {
        send(self.api.clone(), method, path, body).await
    }

    /// Makes `index`, unless it is there.
    async fn prepare(&self, index: &str) -> Result<(), Failed> {
        let there = self.ask(Method::HEAD, &format!("/{index}"), None).await;
        if there.is_ok() {
            return Ok(());
        }
        let word = json!({"type": "keyword"});
        let text = json!({"type": "text"});
        let time = json!({"type": "date", "format": TIME});
        let info = json!({"type": "flat_object"});
        let fields = if index == CONVERSATIONS {
            json!({
                "name": text, "create_time": time, "updated_time": time, "user": word,
                "application_type": word, "additional_info": info,
            })
        } else {
            json!({
                "memory_id": word, "create_time": time, "updated_time": time, "input": text,
                "prompt_template": text, "response": text, "origin": word, "additional_info": info,
                "parent_message_id": word, "trace_number": {"type": "long"},
            })
        };
        let mappings = json!({"_meta": {"schema_version": 2}, "properties": fields});
        let settings = json!({"index.hidden": true});
        internal::create_index(&self.api, index, settings, &mappings).await
    }

    /// Keeps `document`, which is new: its id.
    async fn add(&self, index: &str, document: Map<String, Value>) -> Result<String, Failed> {
        self.prepare(index).await?;
        let path = format!("/{index}/_doc?refresh=true");
        let kept = self
            .ask(Method::POST, &path, Some(&document.into()))
            .await?;
        Ok(kept["_id"].as_str().unwrap_or_default().to_owned())
    }

    /// Changes the fields in `part` of the document `id`: the answer of `_update`.
    async fn change(
        &self,
        index: &str,
        id: &str,
        mut part: Map<String, Value>,
    ) -> Result<Value, Failed> {
        part.insert("updated_time".to_owned(), timestamp());
        let path = format!(
            "/{index}/_update/{}?refresh=true&retry_on_conflict=3",
            encode(id)
        );
        self.ask(Method::POST, &path, Some(&json!({"doc": part})))
            .await
    }

    /// The document `id`, if it is there.
    async fn document(&self, index: &str, id: &str) -> Result<Option<Value>, Failed> {
        let path = format!("/{index}/_doc/{}", encode(id));
        match self.ask(Method::GET, &path, None).await {
            Ok(mut found) => Ok(Some(found["_source"].take())),
            Err(failed) if failed.status == 404 => Ok(None),
            Err(failed) => Err(failed),
        }
    }

    /// The hits of a search for `query` in `index`: their ids and their documents.
    async fn hits(
        &self,
        index: &str,
        (query, sort): (Value, Value),
        Page { from, size }: Page,
    ) -> Result<Vec<(String, Value)>, Failed> {
        let path = format!("/{index}/_search?ignore_unavailable=true");
        let body = json!({"query": query, "sort": [sort], "from": from, "size": size});
        let mut found = self.ask(Method::POST, &path, Some(&body)).await?;
        let Value::Array(hits) = found["hits"]["hits"].take() else {
            return Ok(Vec::new());
        };
        let hit = |mut hit: Value| {
            let id = hit["_id"].as_str().unwrap_or_default().to_owned();
            (id, hit["_source"].take())
        };
        Ok(hits.into_iter().map(hit).collect())
    }

    /// The answer of a search of a client in `index`, which finds only what `narrow` finds too.
    async fn search(
        &self,
        node: &Node,
        (index, narrow): (&str, Option<Value>),
        mut body: Value,
    ) -> Result<Value, OpenSearchError> {
        let Value::Object(parts) = &mut body else {
            return Err(IndexError::parse("a search must be an object").into());
        };
        let private = |name: &String| PRIVATE.contains(&name.as_str());
        if self.user.is_some()
            && let Some(other) = parts.keys().find(|name| !private(name))
        {
            return Err(OpenSearchError::security(format!(
                "a search in conversations cannot have [{other}] while security is on"
            )));
        }
        let mut must: Vec<Value> = parts.remove("query").into_iter().collect();
        must.extend(narrow);
        parts.insert("query".to_owned(), json!({"bool": {"must": must}}));
        parts.insert("version".to_owned(), true.into());
        parts.insert("seq_no_primary_term".to_owned(), true.into());
        internal::check_reach(node, &body)?;
        let path = format!("/{index}/_search?ignore_unavailable=true");
        Ok(self.ask(Method::POST, &path, Some(&body)).await?)
    }

    /// The conversation `id`.
    ///
    /// # Errors
    ///
    /// It is not there, or somebody else began it.
    pub(crate) async fn conversation(&self, id: &str) -> Result<Value, OpenSearchError> {
        let found = self.document(CONVERSATIONS, id).await?;
        let found = found.ok_or_else(|| missing("Memory", id))?;
        match &self.user {
            Some(user) if found["user"].as_str() != Some(user) => {
                Err(OpenSearchError::from(Refusal {
                    status: 401,
                    kind: "status_exception",
                    reason: format!("User [{user}] does not have access to memory {id}"),
                }))
            }
            _ => Ok(found),
        }
    }

    /// The query for the messages of the conversation `id` that are no steps of another one.
    fn said(id: &str) -> Value {
        json!({"bool": {
            "filter": [{"term": {"memory_id": id}}],
            "must_not": [{"exists": {"field": "trace_number"}}],
        }})
    }

    /// The last `count` messages of the conversation `id`, the oldest first.
    pub(crate) async fn recent(&self, id: &str, count: u32) -> Result<Value, OpenSearchError> {
        self.conversation(id).await?;
        let newest = json!({"create_time": "desc"});
        let page = Page {
            from: 0,
            size: count,
        };
        let found = self.hits(MESSAGES, (Self::said(id), newest), page).await?;
        Ok(found
            .into_iter()
            .rev()
            .map(|(_, message)| message)
            .collect())
    }

    /// Adds `message` to the conversation `id`: the id of the message.
    pub(crate) async fn remember(
        &self,
        id: &str,
        mut message: Map<String, Value>,
    ) -> Result<String, OpenSearchError> {
        self.conversation(id).await?;
        let now = timestamp();
        message.insert("memory_id".to_owned(), id.into());
        message.insert("create_time".to_owned(), now.clone());
        message.insert("updated_time".to_owned(), now);
        let kept = self.add(MESSAGES, message).await?;
        self.change(CONVERSATIONS, id, Map::new()).await?;
        Ok(kept)
    }
}

/// The conversations that the sender of a request may see, and whether the answer is to be pretty.
fn opened(
    state: &AppState,
    caller: Option<&Extension<Caller>>,
    (uri, query, known): (&Uri, &Params, &[&str]),
) -> Result<(Memory, bool), Response> {
    let pretty = checked(uri, query, known)?;
    let user = caller.map(|Extension(caller)| caller.0.user.name.as_str());
    Ok((Memory::of(&state.node, user)?, pretty))
}

/// `value` with its parts that are no objects and no lists as texts.
fn texts(name: &str, value: Value) -> Result<Value, OpenSearchError> {
    let refused = || {
        let reason = format!("[{name}] must be an object of texts");
        OpenSearchError::illegal_argument(reason)
    };
    let Value::Object(parts) = value else {
        return Err(refused());
    };
    let parts = parts.into_iter().map(|(name, value)| {
        let text = text(value).ok_or_else(refused)?;
        Ok((name, text.into()))
    });
    Ok(Value::Object(
        parts.collect::<Result<_, OpenSearchError>>()?,
    ))
}

/// A text, a number or a flag as text.
fn text(value: Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text),
        Value::Number(_) | Value::Bool(_) => Some(value.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
