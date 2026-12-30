//! Requests of the node to an API of its own, so that its jobs do what a client's requests would.

pub(crate) mod rolled;

use std::sync::{Arc, OnceLock, Weak};

use axum::{
    BoxError, Router,
    body::{Body, Bytes, to_bytes},
    http::{Extensions, Method, Request, StatusCode, header},
};
use edgewit_core::engine::Engine;
use edgewit_security::{Subject, user::User};
use serde_json::{Value, json};
use tower::ServiceExt as _;

use crate::{
    error::OpenSearchError,
    neural_queries,
    node::Node,
    nodes::neural_stats::Counter,
    security::{self, RunAs},
};

/// A request that failed: its status and the reason of its error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failed {
    pub status: u16,
    pub reason: String,
}

impl Failed {
    /// One that no answer came to.
    pub fn without_answer(reason: impl Into<BoxError>) -> Self {
        Self {
            status: 500,
            reason: reason.into().to_string(),
        }
    }
}

/// The API of the whole cluster, which asks nobody to sign in, once the node has begun.
#[derive(Default)]
pub struct Api(OnceLock<(Weak<Router>, Arc<Engine>)>);

impl std::fmt::Debug for Api {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Api").finish_non_exhaustive()
    }
}

impl Api {
    /// Makes `api` the one that the node asks, for as long as its owner keeps it. Its searches are those of `engine`.
    pub fn set(&self, api: &Arc<Router>, engine: Arc<Engine>) {
        let _ = self.0.set((Arc::downgrade(api), engine));
    }

    /// The API.
    ///
    /// # Errors
    ///
    /// The node starts or stops just now.
    pub(crate) fn get(&self) -> Result<Router, Failed> {
        let api = self.0.get().and_then(|(api, _)| api.upgrade());
        api.map(|api| api.as_ref().clone()).ok_or_else(|| Failed {
            status: 503,
            reason: "the node is not ready".into(),
        })
    }
}

/// `router`, an API of `node`, whose searches can have `neural` queries: the models are asked through it too, so with its
/// permissions.
pub(crate) fn with_neural(node: &Node, router: Router) -> Router {
    match node.api.0.get() {
        Some((_, engine)) => neural_queries::layer(router, Arc::clone(engine), Counter::of(node)),
        None => router,
    }
}

/// How many nodes can hold a copy of an index; 0 when nobody knows.
pub(crate) async fn data_nodes(api: Router) -> u64 {
    let health = send(api, Method::GET, "/_cluster/health", None).await;
    let nodes = health.map(|health| health["number_of_data_nodes"].as_u64());
    nodes.ok().flatten().unwrap_or_default()
}

/// How many replicas a new index of the node's own has: one when there is a node for it.
pub(crate) async fn replicas(api: Router) -> u64 {
    u64::from(data_nodes(api).await > 1)
}

/// Makes the index `name` of the node's own, with one shard besides the other `settings`, unless somebody else was faster.
pub(crate) async fn create_index(
    api: &Router,
    name: &str,
    mut settings: Value,
    mappings: &Value,
) -> Result<(), Failed> {
    settings["number_of_shards"] = json!(1);
    settings["number_of_replicas"] = json!(replicas(api.clone()).await);
    let body = json!({"settings": settings, "mappings": mappings});
    let created = send(api.clone(), Method::PUT, &format!("/{name}"), Some(&body)).await;
    match created {
        Err(failed) if !failed.reason.contains("already exists") => Err(failed),
        _ => Ok(()),
    }
}

/// `api`, which asks nobody to sign in, with the permissions that `user` has now, and what a request to it needs for
/// that. With security off, `api` as it is. `what` names what the user wrote, when nobody did.
pub(crate) fn as_user(
    node: &Node,
    api: &Router,
    user: Option<&User>,
    what: &str,
) -> Result<(Router, Extensions), Failed> {
    let forwarder = &node.forwarder;
    if !forwarder.secured {
        return Ok((with_neural(node, api.clone()), Extensions::new()));
    }
    let layer = forwarder.security.get();
    let layer = layer.ok_or_else(|| Failed::without_answer("security is not ready"))?;
    let user = user.cloned().ok_or_else(|| {
        Failed::without_answer(format!(
            "the {what} was written while security was off: write it again"
        ))
    })?;
    let subject = layer.security.subject(&layer.security.config(), user, None);
    as_subject(node, api, Some(&Arc::new(subject)))
}

/// `api`, which asks nobody to sign in, with the permissions of `subject`, who is signed in, and what a request to it
/// needs for that. With security off, `api` as it is.
pub(crate) fn as_subject(
    node: &Node,
    api: &Router,
    subject: Option<&Arc<Subject>>,
) -> Result<(Router, Extensions), Failed> {
    let mut extensions = Extensions::new();
    let forwarder = &node.forwarder;
    if !forwarder.secured {
        return Ok((with_neural(node, api.clone()), extensions));
    }
    let (Some(layer), Some(subject)) = (forwarder.security.get(), subject) else {
        return Err(Failed::without_answer("security is not ready"));
    };
    extensions.insert(RunAs(Arc::clone(subject)));
    let protected = security::protect(api.clone(), Arc::clone(layer));
    Ok((with_neural(node, protected), extensions))
}

/// Sends a request to `router` and reads its JSON answer. A text is sent as it is, such as the lines of a `_bulk`.
pub(crate) async fn send(
    router: Router,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> Result<Value, Failed> {
    send_with(router, method, path, body, Extensions::new()).await
}

/// [`send`] with `extensions` on the request.
pub(crate) async fn send_with(
    router: Router,
    method: Method,
    path: &str,
    body: Option<&Value>,
    extensions: Extensions,
) -> Result<Value, Failed> {
    let (status, bytes) = exchange(router, method, path, body, extensions).await?;
    let answer: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if status.is_success() {
        return Ok(answer);
    }
    Err(Failed {
        status: status.as_u16(),
        reason: reason_of(&answer).map_or_else(
            || String::from_utf8_lossy(&bytes).into_owned(),
            str::to_owned,
        ),
    })
}

/// Why a request failed, by the error that it was answered. That all shards failed does not say it, their first error does.
fn reason_of(answer: &Value) -> Option<&str> {
    let error = &answer["error"];
    let reason = error["reason"].as_str()?;
    let first = error["root_cause"][0]["reason"].as_str();
    first
        .filter(|_| reason == "all shards failed")
        // One of SQL or PPL that cannot be read says why beside it.
        .or_else(|| {
            error["details"]
                .as_str()
                .filter(|_| reason == "Invalid Query")
        })
        .or(Some(reason))
}

/// Sends a request to `router`; its status and its JSON, whether it failed or not.
pub(crate) async fn answer(
    router: Router,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> Result<(StatusCode, Value), Failed> {
    answer_with(router, method, path, body, Extensions::new()).await
}

/// [`answer`] with `extensions` on the request.
pub(crate) async fn answer_with(
    router: Router,
    method: Method,
    path: &str,
    body: Option<&Value>,
    extensions: Extensions,
) -> Result<(StatusCode, Value), Failed> {
    let (status, bytes) = exchange(router, method, path, body, extensions).await?;
    let answer = serde_json::from_slice(&bytes);
    Ok((status, answer.unwrap_or(Value::Null)))
}

/// Sends a request to `router`; its status and its body as it is.
pub(crate) async fn exchange(
    router: Router,
    method: Method,
    path: &str,
    body: Option<&Value>,
    extensions: Extensions,
) -> Result<(StatusCode, Bytes), Failed> {
    let mut request = Request::builder().method(method).uri(path);
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    let body = body.map_or_else(Body::empty, |body| {
        Body::from(
            body.as_str()
                .map_or_else(|| body.to_string(), str::to_owned),
        )
    });
    let mut request = request.body(body).map_err(Failed::without_answer)?;
    request.extensions_mut().extend(extensions);
    let response = match router.oneshot(request).await {
        Ok(response) => response,
        Err(never) => match never {},
    };
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await;
    Ok((status, bytes.map_err(Failed::without_answer)?))
}

/// Whether a search of a client would read more than the indices that the node sends it to: a query that looks up documents
/// of an index, one that asks a model or that nobody can read here, or a pipeline of its own. The node may do all of that,
/// the client not.
pub(crate) fn reaches_out(search: &Value) -> bool {
    fn looks_up(value: &Value) -> bool {
        match value {
            Value::Object(fields) => {
                let names_an_index = ["index", "_index"]
                    .iter()
                    .any(|name| fields.get(*name).is_some_and(Value::is_string));
                let finds = ["id", "_id", "query"]
                    .iter()
                    .any(|name| fields.contains_key(*name));
                names_an_index && finds
                    || ["indexed_shape", "model_id", "wrapper"]
                        .iter()
                        .any(|name| fields.contains_key(*name))
                    || fields.get("more_like_this").is_some_and(likes_documents)
                    || fields.values().any(looks_up)
            }
            Value::Array(values) => values.iter().any(looks_up),
            _ => false,
        }
    }
    search.get("search_pipeline").is_some() || looks_up(search)
}

/// Whether a `more_like_this` names documents, which can be those that the search does not show.
fn likes_documents(query: &Value) -> bool {
    let named = ["like", "unlike"]
        .iter()
        .filter_map(|name| query.get(*name));
    named
        .flat_map(|like| {
            like.as_array()
                .map_or(std::slice::from_ref(like), Vec::as_slice)
        })
        .any(Value::is_object)
}

/// Refuses a `search` that [`reaches_out`] when security is on.
pub(crate) fn check_reach(node: &Node, search: &Value) -> Result<(), OpenSearchError> {
    if node.forwarder.secured && reaches_out(search) {
        let reason =
            "this search must not read other indices, ask a model or have a search pipeline";
        return Err(OpenSearchError::security(reason));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
