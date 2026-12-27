//! `_plugins/_knn/models` (ADR 0442): the trained models that `knn_vector` fields can name with `model_id`. The model itself is
//! [`edgewit_core::vector_models`]; here is the API. A model is a document of an index, which `_search` reads, and what
//! fields need of it is metadata of the cluster, which every node has.
//! <https://docs.opensearch.org/3.10/vector-search/api/knn/#get-a-model>

mod store;

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, RawQuery, State},
    http::{Method, StatusCode, Uri},
    response::{IntoResponse as _, Response},
};
use edgewit_core::{
    catalog::{Catalog, IndexMeta},
    error::IndexError,
    fields, id,
    ingest::timestamp,
    vector_models::{Model, State as Condition, Training, shown},
};
use serde_json::{Value, json};
use utoipa_axum::{router::OpenApiRouter, routes};

use self::store::{INDEX, Store};
use crate::{
    cluster::route::changing_state,
    documented,
    error::OpenSearchError,
    indices::blocking,
    info::OPENSEARCH_VERSION,
    internal::{self, Failed},
    params, render,
    security::Caller,
    state::AppState,
};

type Params = Vec<(String, String)>;

/// Where the models are.
pub(crate) const PATH: &str = "/_plugins/_knn/models";

/// What a node knows of the trainings.
#[derive(Debug, Default)]
pub struct Trainer {
    /// Held while models change.
    turn: tokio::sync::Mutex<()>,
    asked: AtomicU64,
    failed: AtomicU64,
}

impl Trainer {
    /// How many trainings this node began, and how many of them failed, by OpenSearch's names.
    pub(crate) fn shown(&self) -> [(&'static str, u64); 2] {
        [
            ("training_requests", self.asked.load(Ordering::Relaxed)),
            ("training_errors", self.failed.load(Ordering::Relaxed)),
        ]
    }
}

/// The routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(search, search_post),
        ))
        .routes(documented(&[Method::POST], routes!(train)))
        .routes(documented(&[Method::POST], routes!(train_named)))
        .routes(documented(
            &[Method::GET, Method::DELETE],
            routes!(get, delete),
        ))
}

fn missing(why: String) -> OpenSearchError {
    OpenSearchError::plugin(StatusCode::NOT_FOUND, "resource_not_found_exception", why)
}

/// Makes the change `make` for the model `id` to the metadata of the cluster.
async fn change<T: Send + 'static>(
    state: &AppState,
    id: &str,
    make: impl FnOnce(&Catalog, &str) -> Result<T, IndexError> + Send + 'static,
) -> Result<T, OpenSearchError> {
    let (engine, id) = (Arc::clone(&state.engine), id.to_owned());
    let changed = blocking(move || make(engine.catalog(), &id));
    changing_state(state, PATH, changed).await
}

/// How the index with the models does; `None` without one.
pub(crate) async fn health(state: &AppState) -> Option<String> {
    if !state.engine.catalog().contains(INDEX) {
        return None;
    }
    let path = format!("/_cluster/health/{INDEX}");
    let health = internal::send(state.node.api.get().ok()?, Method::GET, &path, None).await;
    Some(health.ok()?["status"].as_str()?.to_uppercase())
}

/// Whether `id` is a data node.
fn is_there(state: &AppState, id: &str) -> bool {
    let Some(cluster) = &state.cluster else {
        return state.node.id == id;
    };
    let cluster = cluster.state();
    let mut members = cluster.live_members();
    members.any(|member| member.is_data() && member.id == id)
}

/// How many documents of `meta` have a vector in `field`, as far as the caller sees.
async fn count(
    state: &AppState,
    caller: Option<&Extension<Caller>>,
    meta: &IndexMeta,
    field: &str,
) -> Result<u64, Response> {
    let exists = json!({"exists": {"field": field}});
    let query = match meta.mappings.nested_scope(field) {
        Some(path) => json!({"nested": {"path": path, "query": exists}}),
        None => exists,
    };
    let body = json!({"size": 0, "track_total_hits": true, "query": query});
    let subject = caller.map(|Extension(caller)| &caller.0);
    let api = state.node.api.get().map_err(OpenSearchError::from)?;
    let (api, permissions) =
        internal::as_subject(&state.node, &api, subject).map_err(OpenSearchError::from)?;
    let path = format!("/{}/_search", crate::sm_jobs::encode(&meta.name));
    let answer = internal::answer_with(api, Method::POST, &path, Some(&body), permissions);
    match answer.await.map_err(OpenSearchError::from)? {
        (status, answer) if status.is_success() => Ok(answer["hits"]["total"]["value"]
            .as_u64()
            .unwrap_or_default()),
        (status, answer) => Err((status, render::json(&answer, false)).into_response()),
    }
}

/// Trains the model `id`, or one with a new id, from `body`; its id.
async fn made(
    state: &AppState,
    caller: Option<&Extension<Caller>>,
    id: Option<String>,
    preferred: Option<&str>,
    body: &[u8],
) -> Result<String, Response> {
    if body.is_empty() {
        return Err(OpenSearchError::from(IndexError::parse("request body is required")).into());
    }
    let refused = |err: IndexError| OpenSearchError::from(err);
    let body: Value = serde_json::from_slice(body).map_err(|err| {
        refused(IndexError::parse(format!(
            "Failed to parse the request body: {err}"
        )))
    })?;
    let training = Training::read(&body).map_err(refused)?;
    let store = Store::of(&state.node).map_err(OpenSearchError::from)?;
    let trainer = &state.node.trainer;
    let _turn = trainer.turn.lock().await;
    let id = match id {
        Some(id) => id,
        None => id::generate()
            .map_err(|err| OpenSearchError::from(Failed::without_answer(err.to_string())))?,
    };
    if store
        .get(&id)
        .await
        .map_err(OpenSearchError::from)?
        .is_some()
    {
        let why = format!("Model with id=\"{id}\" already exists");
        return Err(refused(IndexError::validation(&why)).into());
    }
    let meta = state.engine.catalog().get(&training.index);
    let field = meta
        .as_ref()
        .and_then(|meta| fields::lookup(&meta.mappings, &training.field));
    let preferred = preferred.filter(|node| !is_there(state, node));
    let wrong = training.wrong(preferred, meta.is_some(), field);
    let Some(meta) = meta.as_ref().filter(|_| wrong.is_empty()) else {
        return Err(refused(IndexError::validations(&wrong)).into());
    };
    let count = count(state, caller, meta, &training.field).await?;
    training.check_count(count).map_err(refused)?;
    trainer.asked.fetch_add(1, Ordering::Relaxed);
    let model = Model {
        id: &id,
        training: &training,
        failure: training.failure(count),
        timestamp: timestamp(),
        node: &state.node.id,
        version: OPENSEARCH_VERSION,
    };
    if model.state() == Condition::Created {
        let gives = model.trained();
        change(state, &id, move |catalog, id| {
            catalog.put_vector_model(id, gives)
        })
        .await?;
    } else {
        trainer.failed.fetch_add(1, Ordering::Relaxed);
    }
    if let Err(failed) = store.create(&id, &model.document()).await {
        change(state, &id, Catalog::remove_vector_model).await?;
        return Err(OpenSearchError::from(failed).into());
    }
    Ok(id)
}

async fn trained(
    state: &AppState,
    caller: Option<&Extension<Caller>>,
    id: Option<String>,
    (uri, query): (&Uri, &Params),
    body: &[u8],
) -> Result<Response, Response> {
    params::check(uri, query, &["preference"])?;
    let pretty = render::is_pretty(query)?;
    let preferred = params::last(query, "preference");
    let id = made(state, caller, id, preferred, body).await?;
    Ok(render::json(&json!({"model_id": id}), pretty))
}

/// Handles `POST /_plugins/_knn/models/_train`: trains a model and gives it an id.
///
/// # Errors
///
/// 400 for a request that cannot be read, or that does not fit the field with the vectors.
#[utoipa::path(
    post,
    path = "/_plugins/_knn/models/_train",
    responses(
        (status = 200, description = "`model_id`, the id of the model. Its `state` says whether it can be used."),
        (status = 400, description = "The request cannot be read, or does not fit the field with the vectors.")
    )
)]
pub async fn train(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    trained(&state, caller.as_ref(), None, (&uri, &query), &body).await
}

/// Handles `POST /_plugins/_knn/models/{model_id}/_train`.
///
/// # Errors
///
/// Those of [`train`], and 400 for an id that a model has.
#[utoipa::path(
    post,
    path = "/_plugins/_knn/models/{model_id}/_train",
    params(("model_id" = String, Path, description = "The id of the new model.")),
    responses(
        (status = 200, description = "`model_id`, the id of the model. Its `state` says whether it can be used."),
        (status = 400, description = "There is such a model, or the request does not fit the field with the vectors.")
    )
)]
pub async fn train_named(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    trained(&state, caller.as_ref(), Some(id), (&uri, &query), &body).await
}

/// Handles `GET /_plugins/_knn/models/{model_id}`.
///
/// # Errors
///
/// 404 without such a model.
#[utoipa::path(
    get,
    path = "/_plugins/_knn/models/{model_id}",
    params(("model_id" = String, Path, description = "The id of the model.")),
    responses(
        (status = 200, description = "What the model is, and in `state` whether it can be used."),
        (status = 404, description = "There is no such model.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let store = Store::of(&state.node).map_err(OpenSearchError::from)?;
    let model = store.get(&id).await.map_err(OpenSearchError::from)?;
    let model = model.ok_or_else(|| missing(format!("Model [{id}] does not exist")))?;
    Ok(render::json(&shown(model), pretty))
}

/// Handles `DELETE /_plugins/_knn/models/{model_id}`.
///
/// # Errors
///
/// 404 without such a model, 409 while a field names it.
#[utoipa::path(
    delete,
    path = "/_plugins/_knn/models/{model_id}",
    params(("model_id" = String, Path, description = "The id of the model.")),
    responses(
        (status = 200, description = "The model is gone."),
        (status = 404, description = "There is no such model."),
        (status = 409, description = "Indices have fields that name the model.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    remove(&state, &id).await?;
    let gone = json!({"model_id": id, "result": "deleted"});
    Ok(render::json(&gone, pretty))
}

async fn remove(state: &AppState, id: &str) -> Result<(), OpenSearchError> {
    let catalog = state.engine.catalog();
    if !catalog.contains(INDEX) {
        return Err(missing(format!(
            "Cannot delete model [{id}]. Model index [{INDEX}] does not exist"
        )));
    }
    let store = Store::of(&state.node)?;
    let _turn = state.node.trainer.turn.lock().await;
    if store.get(id).await?.is_none() {
        return Err(missing(format!(
            "Unable to delete model [{id}]. Model does not exist"
        )));
    }
    let users = change(state, id, Catalog::remove_vector_model).await?;
    if !users.is_empty() {
        let why = format!(
            "Cannot delete model [{id}].  Model is in use by the following indices [{}], which must be deleted first.",
            users.join(", ")
        );
        return Err(OpenSearchError::plugin(
            StatusCode::CONFLICT,
            "delete_model_exception",
            why,
        ));
    }
    Ok(store.delete(id).await?)
}

/// Handles `GET /_plugins/_knn/models/_search`: searches the models like the documents of an index.
///
/// # Errors
///
/// 404 before the first model, 400 for a search that cannot be run.
#[utoipa::path(
    get,
    path = "/_plugins/_knn/models/_search",
    responses(
        (status = 200, description = "The models that match, as the hits of a search."),
        (status = 404, description = "No model was ever trained.")
    )
)]
pub async fn search(
    State(state): State<AppState>,
    RawQuery(raw): RawQuery,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let refused = |why: &str| OpenSearchError::illegal_argument(why).into_response();
    if params::last(&query, "index").is_some() {
        return Err(refused(
            "request contains an unrecognized parameter: [ index ]",
        ));
    }
    let size = params::last(&query, "size").and_then(|size| size.parse::<i64>().ok());
    if size.is_some_and(|size| !(1..=1000).contains(&size)) {
        return Err(refused("size must be between 1 and 1000 inclusive"));
    }
    let given: Value = serde_json::from_slice(&body).unwrap_or_default();
    internal::check_reach(&state.node, &given)?;
    let store = Store::of(&state.node).map_err(OpenSearchError::from)?;
    let body = String::from_utf8_lossy(&body).into_owned();
    let answer = store.search(raw.as_deref().unwrap_or_default(), body);
    let (status, answer) = answer.await.map_err(OpenSearchError::from)?;
    let pretty = render::is_pretty(&query)?;
    Ok((status, render::json(&answer, pretty)).into_response())
}

/// Handles `POST /_plugins/_knn/models/_search`: the search of `GET`.
///
/// # Errors
///
/// Those of [`search`].
#[utoipa::path(
    post,
    path = "/_plugins/_knn/models/_search",
    responses(
        (status = 200, description = "The models that match, as the hits of a search."),
        (status = 404, description = "No model was ever trained.")
    )
)]
pub async fn search_post(
    state: State<AppState>,
    raw: RawQuery,
    query: Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    search(state, raw, query, body).await
}
