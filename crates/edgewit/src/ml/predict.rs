//! Calls of models: `_plugins/_ml/models/{id}/_predict` and `_plugins/_ml/_predict/{algorithm}/{id}`.

use std::time::{Duration, Instant};

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_ml::{
    embedding,
    model::Model,
    pre::Input,
    predict::{self, input},
    registry::Called,
    similarity,
    tensor::{self, Output},
    words,
};

use serde_json::Value;

use super::{
    Params, checked,
    limits::Asking,
    local::{self, Work},
    parse, settings, store, train,
};
use crate::{error::OpenSearchError, node::Node, render, security::Caller, state::AppState};

/// What a model is asked: by a request, whose body is read as the model takes it, or for the vectors of texts,
/// for the words that stand for them, or for how well they answer a question.
#[derive(Debug)]
pub enum Question<'a> {
    Body { algorithm: &'a str, body: &'a [u8] },
    Vectors(embedding::Call),
    Words(words::Call),
    Scores(similarity::Call),
}

/// What the model that `call` names says to `question`.
///
/// # Errors
///
/// The model is not there or may not be called, or its server refuses the call.
pub async fn ask(
    node: &Node,
    call: Asking<'_>,
    question: Question<'_>,
) -> Result<Vec<Output>, OpenSearchError> {
    let Asking {
        registry,
        model: id,
        ..
    } = call;
    let called = registry.called(id, node.settings.is_on(settings::AUTO_DEPLOY))?;
    let model = registry.model(id)?;
    let counts = &node.ml.counts;
    let _running = counts.begin();
    let mut taken = None;
    let begun = Instant::now();
    let said = said(node, (call, called), question, &mut taken).await;
    let is_failed = said.is_err();
    counts.count(model.algorithm(), Some(id), "predict", is_failed);
    let taken = taken.map(millis);
    counts.time(id, |times| {
        times.add(model.last_deployed_time, millis(begun.elapsed()), taken);
    });
    said
}

fn millis(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

/// What `called`, the model of `call`, says to `question`, and how long it takes to answer once the question is read.
async fn said(
    node: &Node,
    (call, called): (Asking<'_>, Called<'_>),
    question: Question<'_>,
    taken: &mut Option<Duration>,
) -> Result<Vec<Output>, OpenSearchError> {
    let read = |body| parse(body, "request body is required");
    let may = || node.ml.limits.check(call);
    let begun;
    let said = match called {
        Called::Connector(connector) => {
            let input = match question {
                Question::Body { algorithm, body } => input(algorithm, &read(body)?)?,
                Question::Vectors(embedding::Call { texts, .. })
                | Question::Words(words::Call { texts, .. }) => {
                    Input::Docs(texts.into_iter().map(Value::from).collect())
                }
                Question::Scores(call) => predict::similarity(call.query, call.texts),
            };
            begun = Instant::now();
            node.ml
                .call(&node.settings, connector, &input, &may)
                .await?
        }
        Called::Model(model) => {
            let function = local::content(model)?.0.function;
            function.check(match &question {
                Question::Body { algorithm, .. } => algorithm,
                Question::Vectors(_) => "text_embedding",
                Question::Words(_) => "sparse_encoding",
                Question::Scores(_) => "text_similarity",
            })?;
            let work = match question {
                Question::Body { body, .. } => Work::read(function, &read(body)?)?,
                Question::Vectors(call) => Work::Embed(call),
                Question::Words(call) => Work::Find(call),
                Question::Scores(call) => Work::Compare(call),
            };
            may()?;
            begun = Instant::now();
            node.ml.local.call(node, call.model, model, work).await?
        }
    };
    *taken = Some(begun.elapsed());
    Ok(said)
}

async fn answered(
    state: &AppState,
    caller: Option<Extension<Caller>>,
    (algorithm, id): (&str, &str),
    uri: &Uri,
    query: &Params,
    body: &[u8],
) -> Result<Response, Response> {
    let pretty = checked(uri, query, &[])?;
    let registry = store::read(state).await?;
    if let Some(learned) = registry.model(id).ok().and_then(Model::learned) {
        let caller = caller.map(|caller| caller.0.0);
        let answer = train::predicted(state, caller, (id, learned), body).await?;
        return Ok(render::json(&answer, pretty));
    }
    let question = Question::Body { algorithm, body };
    let call = Asking {
        registry: &registry,
        model: id,
        user: caller.as_ref().map(|caller| caller.0.0.user.name.as_str()),
    };
    let outputs = ask(&state.node, call, question).await?;
    Ok(render::json(&tensor::answer(&outputs), pretty))
}

/// Handles `POST /_plugins/_ml/models/{id}/_predict`: calls a model.
///
/// # Errors
///
/// 400 for a call that cannot be made, 404 without the model, and the status of a model server that refuses.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/{id}/_predict",
    params(("id" = String, Path, description = "The model.")),
    responses(
        (status = 200, description = "What the model says."),
        (status = 400, description = "It cannot be used."),
        (status = 404, description = "No such model."),
        (status = 500, description = "The model server cannot be reached.")
    )
)]
pub async fn model(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answered(&state, caller, ("remote", &id), &uri, &query, &body).await
}

/// Handles `POST /_plugins/_ml/_predict/{algorithm}/{id}`: calls a model with the input of `algorithm`, such as `text_embedding`.
///
/// # Errors
///
/// 400 for a call that cannot be made, 404 without the model, and the status of a model server that refuses.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/_predict/{algorithm}/{id}",
    params(("algorithm" = String, Path, description = "What the model stands for."),("id" = String, Path, description = "The model.")),
    responses(
        (status = 200, description = "What the model says."),
        (status = 400, description = "It cannot be used."),
        (status = 404, description = "No such model."),
        (status = 500, description = "The model server cannot be reached.")
    )
)]
pub async fn algorithm(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path((algorithm, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answered(&state, caller, (&algorithm, &id), &uri, &query, &body).await
}
