//! Algorithms that learn from rows (ADR 0484): `_plugins/_ml/_train/{algorithm}`, `_plugins/_ml/_train_predict/{algorithm}`,
//! and what a trained model says about the rows of a `_predict`. The rows are in the request, or are the documents that a
//! search finds, which is made with the rights of the caller.

use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, StatusCode, Uri},
    response::{IntoResponse as _, Response},
};
use edgewit_core::{learning, stop};
use edgewit_learn::{
    Fault,
    algorithm::{Algorithm, Parameters, Trained},
    frame::Frame,
    request::{Input, Request},
};
use edgewit_ml::{Refusal, registry::local::begun};
use edgewit_security::Subject;
use serde_json::{Value, json};

use super::{Params, checked, local::jobs, parse, store};
use crate::{
    error::OpenSearchError, internal, params, render, search, security::Caller, sm_jobs::encode,
    state::AppState,
};

/// The first version whose nodes can read a trained model.
const SINCE: (u64, u64) = (34, 1);

/// Why a request failed: for a reason of its own, or as the search for its rows did.
pub(super) enum Failed {
    Own(OpenSearchError),
    Search(StatusCode, Value),
}

impl From<OpenSearchError> for Failed {
    fn from(error: OpenSearchError) -> Self {
        Self::Own(error)
    }
}

impl From<Fault> for Failed {
    fn from(fault: Fault) -> Self {
        Self::Own(Refusal::from(fault).into())
    }
}

impl From<internal::Failed> for Failed {
    fn from(failed: internal::Failed) -> Self {
        Self::Own(failed.into())
    }
}

impl From<Failed> for Response {
    fn from(failed: Failed) -> Self {
        match failed {
            Failed::Own(error) => error.into_response(),
            Failed::Search(status, answer) => {
                (status, render::json(&answer, false)).into_response()
            }
        }
    }
}

impl From<Failed> for OpenSearchError {
    /// For a task, which keeps only the reason.
    fn from(failed: Failed) -> Self {
        match failed {
            Failed::Own(error) => error,
            Failed::Search(status, answer) => {
                let reason = answer["error"]["reason"].as_str().unwrap_or_default();
                Refusal::status(status.as_u16(), reason).into()
            }
        }
    }
}

fn algorithm(name: &str) -> Result<Algorithm, Refusal> {
    Algorithm::named(name).ok_or_else(|| Refusal::bad("Wrong function name"))
}

fn read(algorithm: Algorithm, body: &[u8]) -> Result<Request, OpenSearchError> {
    let body = parse(body, "request body is required")?;
    let request = Request::read(algorithm, &body).map_err(Refusal::from)?;
    Ok(request)
}

/// What a search for `query` in the `indices` of a path finds, with the rights of `caller`.
pub(super) async fn found(
    state: &AppState,
    caller: Option<&Arc<Subject>>,
    indices: &str,
    query: &Value,
) -> Result<Value, Failed> {
    let node = &state.node;
    let (api, extensions) = internal::as_subject(node, &node.api.get()?, caller)?;
    let path = format!("/{indices}/_search");
    let asked = internal::answer_with(api, Method::POST, &path, Some(query), extensions);
    let (status, answer) = asked.await?;
    if status.is_success() {
        Ok(answer)
    } else {
        Err(Failed::Search(status, answer))
    }
}

/// The rows that `input` has or finds.
async fn rows(
    state: &AppState,
    caller: Option<&Arc<Subject>>,
    input: Input,
) -> Result<Frame, Failed> {
    let (indices, query) = match input {
        Input::Rows(frame) => return Ok(frame),
        Input::Search { indices, query } => (indices, query),
    };
    let names: Vec<String> = indices.iter().map(|name| encode(name)).collect();
    let mut answer = found(state, caller, &names.join(","), &query).await?;
    let hits = answer["hits"]["hits"].as_array_mut();
    let hits = hits.into_iter().flatten();
    let documents: Vec<Value> = hits.map(|hit| hit["_source"].take()).collect();
    Ok(Frame::of_documents(&documents)?)
}

/// Runs `work` as a search runs: when the node has room for it, and for as long as somebody waits.
async fn run<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Fault> + Send + 'static,
) -> Result<T, OpenSearchError> {
    let done = search::refusable("", work).await?;
    Ok(done.map_err(Refusal::from)?)
}

/// What `learn` makes of the rows of `request`, counted as `action`.
async fn counted<T: Send + 'static>(
    state: &AppState,
    caller: Option<&Arc<Subject>>,
    request: Request,
    (algorithm, action): (Algorithm, &'static str),
    learn: impl FnOnce(&Parameters, &Frame) -> Result<T, Fault> + Send + 'static,
) -> Result<T, Failed> {
    let counts = &state.node.ml.counts;
    let _running = counts.begin();
    let done = async {
        let mut frame = rows(state, caller, request.input).await?;
        learning::dated(&mut frame, &request.parameters)?;
        Ok(run(move || learn(&request.parameters, &frame)).await?)
    }
    .await;
    counts.count(algorithm.name(), None, action, done.is_err());
    done
}

/// The model that the rows of `request` teach.
async fn trained(
    state: &AppState,
    caller: Option<&Arc<Subject>>,
    (algorithm, request): (Algorithm, Request),
) -> Result<Trained, Failed> {
    let what = (algorithm, "train");
    let learn = |parameters: &Parameters, frame: &Frame| parameters.train(frame, &|| !stop::now());
    counted(state, caller, request, what, learn).await
}

fn answer(frame: &Frame) -> Value {
    json!({"status": "COMPLETED", "prediction_result": frame.show()})
}

/// What the model `id`, which `learned` from rows, says about those that `body` has or finds.
pub(super) async fn predicted(
    state: &AppState,
    caller: Option<Arc<Subject>>,
    (id, learned): (&str, &Trained),
    body: &[u8],
) -> Result<Value, Response> {
    let algorithm = learned.algorithm();
    let request = read(algorithm, body)?;
    let counts = &state.node.ml.counts;
    let _running = counts.begin();
    let said = async {
        request.parameters.check()?;
        let mut frame = rows(state, caller.as_ref(), request.input).await?;
        learning::dated(&mut frame, &request.parameters)?;
        let learned = learned.clone();
        let said = run(move || learned.predict(&frame, &request.parameters)).await?;
        Ok::<_, Failed>(answer(&said))
    }
    .await;
    counts.count(algorithm.name(), Some(id), "predict", said.is_err());
    Ok(said?)
}

/// Handles `POST /_plugins/_ml/_train/{algorithm}`: lets an algorithm learn from rows, and keeps what it learned as a model.
/// With `async=true` it goes on after the answer, which has the `task_id` of the task that will name the model.
///
/// # Errors
///
/// 400 for rows or parameters that cannot be used, and what the search for the rows answers when it fails.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/_train/{algorithm}",
    params(
        ("algorithm" = String, Path, description = "The algorithm: `kmeans`, `linear_regression`, `logistic_regression`, `batch_rcf`, `fit_rcf` or `rcf_summarize`."),
        ("async" = Option<bool>, Query, description = "Whether to answer at once, with a task."),
    ),
    responses(
        (status = 200, description = "The `model_id`, or the `task_id`."),
        (status = 400, description = "It cannot be used."),
        (status = 404, description = "No such index."),
        (status = 500, description = "A value is no number.")
    )
)]
pub async fn train(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["async"])?;
    let is_async = params::boolean(&query, "async")?.unwrap_or_default();
    let algorithm = algorithm(&name).map_err(OpenSearchError::from)?;
    let request = read(algorithm, &body)?;
    let since = state.engine.check_since("a trained model", SINCE);
    since.map_err(OpenSearchError::from)?;
    let caller = caller.map(|Extension(caller)| caller.0);
    let work = (algorithm, request);
    if is_async {
        let task = later(&state, caller, work).await?;
        return Ok(render::json(&begun(&task, false), pretty));
    }
    let trained = Box::pin(trained(&state, caller.as_ref(), work)).await?;
    let kept = store::change_later(&state, move |registry, at| registry.learn(trained, at));
    let answer = json!({"model_id": kept.await?, "status": "COMPLETED"});
    Ok(render::json(&answer, pretty))
}

/// Trains beside the requests, and gives the id of the task.
async fn later(
    state: &AppState,
    caller: Option<Arc<Subject>>,
    work: (Algorithm, Request),
) -> Result<String, OpenSearchError> {
    let (algorithm, input) = (work.0, work.1.input.kind());
    let begun = jobs::begin_later(state, move |registry, at| {
        Ok(((), registry.begin_training(algorithm, input, at)?))
    });
    let ((), task) = begun.await?;
    let (state, id) = (state.clone(), task.clone());
    tokio::spawn(async move {
        let kept = async {
            let trained = Box::pin(trained(&state, caller.as_ref(), work)).await?;
            let id = id.clone();
            store::change_later(&state, move |registry, at| {
                registry.end_training(&id, trained, at)
            })
            .await
        };
        let done = kept.await;
        jobs::ended(&state, &id, done).await;
    });
    Ok(task)
}

/// Handles `POST /_plugins/_ml/_train_predict/{algorithm}`: lets an algorithm learn from rows, and answers what that says
/// about the same rows. No model is kept.
///
/// # Errors
///
/// 400 for rows or parameters that cannot be used, and what the search for the rows answers when it fails.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/_train_predict/{algorithm}",
    params(
        ("algorithm" = String, Path, description = "The algorithm: `kmeans`, `batch_rcf`, `fit_rcf` or `rcf_summarize`."),
        ("async" = Option<bool>, Query, description = "Taken and not followed, as in OpenSearch."),
    ),
    responses(
        (status = 200, description = "What was learned about each row."),
        (status = 400, description = "It cannot be used."),
        (status = 404, description = "No such index."),
        (status = 500, description = "A value is no number.")
    )
)]
pub async fn train_predict(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["async"])?;
    params::boolean(&query, "async")?;
    let algorithm = algorithm(&name).map_err(OpenSearchError::from)?;
    let can = algorithm.check_both().map_err(Refusal::from);
    can.map_err(OpenSearchError::from)?;
    let request = read(algorithm, &body)?;
    let caller = caller.map(|Extension(caller)| caller.0);
    let what = (algorithm, "train_predict");
    let learn = |parameters: &Parameters, frame: &Frame| {
        parameters.train_and_predict(frame, &|| !stop::now())
    };
    let said = Box::pin(counted(&state, caller.as_ref(), request, what, learn)).await?;
    Ok(render::json(&answer(&said), pretty))
}
