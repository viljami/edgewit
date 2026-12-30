//! Ingest pipelines (ADR 0042): `PUT|GET|DELETE /_ingest/pipeline/{id}`, `GET /_ingest/pipeline`, `_simulate`, and
//! `GET /_ingest/processor/grok` (ADR 0043).
//! Writes run them through [`apply`].
//! <https://docs.opensearch.org/3.10/api-reference/ingest-apis/index/>

pub(crate) mod again;
pub mod apply;
pub mod batch;
pub(crate) mod models;
mod named;
mod several;
pub mod simulate;

use std::{convert::Infallible, sync::Arc};

use axum::{
    body::Bytes,
    extract::{FromRef, FromRequestParts, Path, Query, State},
    http::{Uri, request::Parts},
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    ingest::{SCRIPTS_SINCE, has_scripts, store::Pipelines},
};
use edgewit_security::Subject;
use serde_json::{Map, Value, json};

use crate::{
    auto_create::AutoCreate,
    cluster::{self, Cluster},
    error::OpenSearchError,
    indices::blocking,
    params,
    pressure::Held,
    render,
    security::Caller,
    state::AppState,
};

const PUT_PARAMS: &[&str] = &["timeout", "cluster_manager_timeout", "master_timeout"];
const GET_PARAMS: &[&str] = &["cluster_manager_timeout", "master_timeout"];

type Params = Query<Vec<(String, String)>>;

/// What writes and the pipeline APIs run with: the stored pipelines, and who asks where.
#[derive(Debug, Clone)]
pub struct Ingest {
    pub pipelines: Arc<Pipelines>,
    /// Where the write is when its pipelines would run.
    pub(crate) stage: Stage,
    /// Creates the index a document goes to when it is missing (ADR 0124).
    pub(crate) auto_create: AutoCreate,
    /// Who writes, when security is on: a pipeline may move a document only where they may write.
    pub(crate) caller: Option<Arc<Subject>>,
    /// What the write counts for in the node's memory; `None` for one of the node itself.
    pub(crate) held: Option<Arc<Held>>,
    /// The models that processors ask.
    pub(crate) models: models::Asker,
}

/// Where a write is when its pipelines would run (ADR 0157).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// On a single node, or on the node of a cluster that the client asked: a pipeline may move the document.
    Unrouted,
    /// On the node with the document's shard, while a node of the cluster is too old for [`Stage::Unrouted`]: a pipeline
    /// may not move the document.
    Shard,
    /// On the node with the document's shard, after the node that the client asked ran the pipelines.
    Done,
}

impl FromRef<AppState> for Ingest {
    fn from_ref(state: &AppState) -> Self {
        Self {
            pipelines: Arc::clone(&state.node.pipelines),
            stage: if state.cluster.is_some() {
                Stage::Shard
            } else {
                Stage::Unrouted
            },
            auto_create: AutoCreate::from_ref(state),
            caller: None,
            held: None,
            models: models::Asker(Arc::clone(&state.node)),
        }
    }
}

impl Ingest {
    /// That of a node of `cluster` which writes documents through the cluster's `_bulk`: it runs their pipelines before
    /// they are routed, once every node knows such documents and when the user is known whose rights count.
    pub(crate) fn before_routing(mut self, cluster: &Cluster) -> Self {
        let known = self.caller.is_some() || cluster.security.get().is_none();
        if known && cluster.state().all_have(cluster::ingest::SINCE) {
            self.stage = Stage::Unrouted;
        }
        self
    }
}

/// For a write: with its caller.
impl FromRequestParts<AppState> for Ingest {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let caller = parts.extensions.get::<Caller>();
        let mut ingest = Self {
            caller: caller.map(|caller| Arc::clone(&caller.0)),
            held: parts.extensions.get().cloned(),
            ..Self::from_ref(state)
        };
        if ingest.stage == Stage::Shard && cluster::ingest::is_done(&parts.headers) {
            ingest.stage = Stage::Done;
        }
        Ok(ingest)
    }
}

/// Handles `PUT /_ingest/pipeline/{id}`: creates or replaces the pipeline.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for a body it refuses, and a 400 for what Edgewit does not support.
#[utoipa::path(
    put,
    path = "/_ingest/pipeline/{id}",
    params(("id" = String, Path, description = "The pipeline's id.")),
    responses((status = 200, description = "The pipeline was stored."))
)]
pub async fn put(
    State(ingest): State<Ingest>,
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, PUT_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let body: Value = crate::ingest::body(&body).map_err(OpenSearchError::from)?;
    blocking(move || {
        if has_scripts(&body) {
            engine.check_since("an ingest pipeline with scripts", SCRIPTS_SINCE)?;
        }
        ingest.pipelines.put(&id, body)
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `GET /_ingest/pipeline/{id}`: `id` is a comma list of ids and `*` globs. A missing id is left out; when
/// none is found the answer is a 404 with `{}`, as in OpenSearch.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_ingest/pipeline/{id}",
    params(("id" = String, Path, description = "Pipeline ids or `*` globs.")),
    responses((status = 200, description = "The pipelines by id."), (status = 404, description = "None matches."))
)]
pub async fn get(
    State(ingest): State<Ingest>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    list(&ingest, &uri, &query, Some(id)).await
}

/// Handles `GET /_ingest/pipeline`: every pipeline.
///
/// # Errors
///
/// 400 for an unrecognized parameter.
#[utoipa::path(
    get,
    path = "/_ingest/pipeline",
    responses((status = 200, description = "Every pipeline by id."))
)]
pub async fn get_all(
    State(ingest): State<Ingest>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    list(&ingest, &uri, &query, None).await
}

async fn list(
    ingest: &Ingest,
    uri: &Uri,
    query: &[(String, String)],
    ids: Option<String>,
) -> Result<Response, Response> {
    params::check(uri, query, GET_PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let pipelines = Arc::clone(&ingest.pipelines);
    let named = ids.is_some();
    let found = blocking(move || pipelines.get(ids.as_deref())).await?;
    let body: Map<String, Value> = found.into_iter().collect();
    let empty = body.is_empty();
    let mut response = render::json(&Value::Object(body), pretty);
    if named && empty {
        *response.status_mut() = axum::http::StatusCode::NOT_FOUND;
    }
    Ok(response)
}

/// Handles `DELETE /_ingest/pipeline/{id}`: `id` is a comma list of ids and `*` globs.
///
/// # Errors
///
/// 404 `resource_not_found_exception` when nothing matches.
#[utoipa::path(
    delete,
    path = "/_ingest/pipeline/{id}",
    params(("id" = String, Path, description = "Pipeline ids or `*` globs.")),
    responses((status = 200, description = "The pipelines were deleted."))
)]
pub async fn delete(
    State(ingest): State<Ingest>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, PUT_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    blocking(move || ingest.pipelines.delete(&id)).await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

/// Handles `GET /_ingest/processor/grok`: the built-in grok patterns by name. `s` sorts them in OpenSearch; Edgewit
/// always answers them sorted.
///
/// # Errors
///
/// 400 for an unrecognized parameter or an `s` that is not a boolean.
#[utoipa::path(
    get,
    path = "/_ingest/processor/grok",
    responses((status = 200, description = "The built-in grok patterns by name."))
)]
pub async fn grok_patterns(uri: Uri, Query(query): Params) -> Result<Response, Response> {
    params::check(&uri, &query, &["s"])?;
    let pretty = render::is_pretty(&query)?;
    params::boolean(&query, "s").map_err(axum::response::IntoResponse::into_response)?;
    let patterns = edgewit_core::ingest::grok::builtin();
    Ok(render::json(&json!({"patterns": *patterns}), pretty))
}

/// A JSON request body, with OpenSearch's error for an empty one.
pub(crate) fn body(bytes: &[u8]) -> Result<Value, IndexError> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Err(IndexError::parse(
            "request body or source parameter is required",
        ));
    }
    serde_json::from_slice(bytes)
        .map_err(|err| IndexError::parse(format!("failed to parse the request body: {err}")))
}

#[cfg(test)]
mod tests;
