//! User Behavior Insights (ADR 0348): a search that says in `ext.ubi` who sent it is kept in the index `ubi_queries` with
//! what it found. What users did with it afterwards, clients write to `ubi_events` themselves.
//! <https://docs.opensearch.org/3.10/search-plugins/ubi/index/>

use std::sync::Arc;

use axum::{
    Router,
    body::Bytes,
    extract::{Query, State},
    http::{Method, StatusCode, Uri},
    response::{IntoResponse as _, Response},
};
use edgewit_core::{
    date_render,
    engine::Engine,
    error::IndexError,
    id,
    search::{
        now,
        request::SearchRequest,
        ubi::{NAME, Ubi},
    },
};
use serde_json::{Map, Value, json};

use crate::{
    error::OpenSearchError,
    internal::{self, Failed, send},
    node::Node,
    params,
    search::timeout,
    state::AppState,
};

/// The indices of the searches and of what users did.
pub(crate) const QUERIES: &str = "ubi_queries";
pub(crate) const EVENTS: &str = "ubi_events";

/// A search that is to be kept.
#[derive(Debug)]
pub(crate) struct Noted {
    ubi: Ubi,
    /// The search as it was sent.
    query: String,
}

/// What `parsed`, sent as `body`, says about its user, and the body without it: the other nodes need not know.
pub(crate) fn take(parsed: &mut SearchRequest, body: Bytes) -> (Option<Noted>, Bytes) {
    let Some(ubi) = parsed.ubi.take() else {
        return (None, body);
    };
    let noted = Noted {
        ubi: *ubi,
        query: String::from_utf8_lossy(&body).into_owned(),
    };
    let read = serde_json::from_slice::<Map<String, Value>>(&body).unwrap_or_default();
    let mut ext = read.get("ext").cloned().unwrap_or_default();
    if let Some(ext) = ext.as_object_mut() {
        ext.remove(NAME);
    }
    (Some(noted), timeout::with(&body, "ext", &ext).into())
}

impl Noted {
    /// Keeps the search with the ids of the documents in its `answer`, in the background: nobody waits for that, and the
    /// search is fine when it fails. The id of the search, which is new when it has none.
    ///
    /// # Errors
    ///
    /// The system has no randomness.
    pub fn keep(
        self,
        engine: &Arc<Engine>,
        node: &Arc<Node>,
        answer: &Value,
    ) -> Result<String, OpenSearchError> {
        let Self { ubi, query } = self;
        let id = match ubi.query_id {
            Some(id) => id,
            None => id::uuid().map_err(IndexError::from)?,
        };
        let field = ubi.object_id_field.filter(|field| !field.is_empty());
        let document = json!({
            "timestamp": date_render::render("strict_date_time", now()),
            "query_id": id,
            "query_response_id": id::uuid().map_err(IndexError::from)?,
            "query_response_hit_ids": found(answer, field.as_deref()),
            "user_query": ubi.user_query.unwrap_or_default(),
            "client_id": ubi.client_id.unwrap_or_default(),
            "application": ubi.application,
            "query_attributes": ubi.query_attributes,
            "query": query,
        });
        let (engine, node) = (Arc::clone(engine), Arc::clone(node));
        tokio::spawn(async move {
            if let Err(failed) = write(&engine, &node, &document).await {
                tracing::warn!("cannot keep a search in [{QUERIES}]: {}", failed.reason);
            }
        });
        Ok(id)
    }
}

/// Shows in `answer` that its search has the id `id`.
pub(crate) fn show(answer: &mut Value, id: &str) {
    answer["ext"][NAME] = json!({"query_id": id});
}

/// The ids of what a search found: the `field` of the documents, or their own ids without one.
fn found(answer: &Value, field: Option<&str>) -> Vec<Value> {
    let hits = answer["hits"]["hits"].as_array().into_iter().flatten();
    let ids = hits.map(|hit| match field.map(|field| &hit["_source"][field]) {
        None => hit["_id"].clone(),
        Some(Value::Null) => Value::Null,
        Some(Value::String(id)) => json!(id),
        Some(other) => json!(other.to_string()),
    });
    ids.collect()
}

async fn write(engine: &Engine, node: &Node, document: &Value) -> Result<(), Failed> {
    let api = node.api.get()?;
    prepare(&api, engine, QUERIES).await?;
    let path = format!("/{QUERIES}/_doc");
    send(api, Method::POST, &path, Some(document))
        .await
        .map(|_| ())
}

/// Makes `index`, one of the two, unless it is there.
async fn prepare(api: &Router, engine: &Engine, index: &str) -> Result<(), Failed> {
    if engine.catalog().get(index).is_some() {
        return Ok(());
    }
    let mappings = if index == QUERIES {
        queries()
    } else {
        events()
    };
    let settings = json!({"index.priority": i32::MAX});
    internal::create_index(api, index, settings, &mappings).await
}

/// A keyword of at most so many characters.
fn word(longest: u32) -> Value {
    json!({"type": "keyword", "ignore_above": longest})
}

fn queries() -> Value {
    json!({"dynamic": false, "properties": {
        "timestamp": {"type": "date", "format": "strict_date_time"},
        "query_id": word(100),
        "query": {"type": "text"},
        "query_response_id": word(100),
        "query_response_hit_ids": {"type": "keyword"},
        "user_query": {"type": "keyword"},
        "query_attributes": {"type": "flat_object"},
        "client_id": word(100),
        "application": word(100),
    }})
}

fn events() -> Value {
    let whole = json!({"type": "integer"});
    let text = json!({"type": "text", "fields": {"keyword": word(256)}});
    json!({"properties": {
        "application": word(256),
        "action_name": word(100),
        "client_id": word(100),
        "query_id": word(100),
        "message": word(1024),
        "message_type": word(100),
        "user_query": {"type": "keyword"},
        "timestamp": {
            "type": "date", "format": "strict_date_time", "ignore_malformed": true, "doc_values": true
        },
        "event_attributes": {"dynamic": true, "properties": {
            "position": {"properties": {
                "ordinal": whole, "x": whole, "y": whole, "page_depth": whole, "scroll_depth": whole, "trail": text,
            }},
            "object": {"properties": {
                "internal_id": {"type": "keyword"},
                "object_id": word(256),
                "object_id_field": word(100),
                "name": word(256),
                "description": text,
                "object_detail": {"type": "object"},
            }},
        }},
    }})
}

/// Handles `POST /_plugins/ubi/initialize`: makes the indices `ubi_queries` and `ubi_events` unless they are there.
///
/// # Errors
///
/// 400 for an unknown parameter, and those of making an index.
#[utoipa::path(
    post,
    path = "/_plugins/ubi/initialize",
    responses((status = 200, description = "The indices are there."))
)]
pub async fn initialize(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let made = async {
        let api = state.node.api.get()?;
        prepare(&api, &state.engine, EVENTS).await?;
        prepare(&api, &state.engine, QUERIES).await
    };
    made.await.map_err(OpenSearchError::from)?;
    Ok((StatusCode::OK, r#"{"message": "UBI indexes created."}"#).into_response())
}
