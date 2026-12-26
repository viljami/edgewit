//! Calls of models: `_plugins/_ml/models/{id}/_predict` and `_plugins/_ml/_predict/{algorithm}/{id}`.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_ml::{
    embedding::{self, Call},
    pre::Input,
    predict::input,
    registry::{Called, Registry},
    tensor::{self, Output},
};

use serde_json::Value;

use super::{Params, checked, parse, settings, store};
use crate::{error::OpenSearchError, node::Node, render, state::AppState};

/// What a model is asked: by a request, whose body is read as the model takes it, or for the vectors of texts.
#[derive(Debug)]
pub enum Question<'a> {
    Body { algorithm: &'a str, body: &'a [u8] },
    Vectors(Call),
}

/// What the model `id` of `registry` says to `question`.
///
/// # Errors
///
/// The model is not there or may not be called, or its server refuses the call.
pub async fn ask(
    node: &Node,
    registry: &Registry,
    id: &str,
    question: Question<'_>,
) -> Result<Vec<Output>, OpenSearchError> {
    let called = registry.called(id, node.settings.is_on(settings::AUTO_DEPLOY))?;
    let read = |body| parse(body, "request body is required");
    Ok(match called {
        Called::Connector(connector) => {
            let input = match question {
                Question::Body { algorithm, body } => input(algorithm, &read(body)?)?,
                Question::Vectors(call) => {
                    Input::Docs(call.texts.into_iter().map(Value::from).collect())
                }
            };
            node.ml.call(&node.settings, connector, &input).await?
        }
        Called::Model(model) => {
            let call = match question {
                Question::Body { algorithm, body } => {
                    embedding::check(algorithm)?;
                    Call::read(&read(body)?)?
                }
                Question::Vectors(call) => call,
            };
            node.ml.local.call(node, id, model, &call).await?
        }
    })
}

async fn answered(
    state: &AppState,
    (algorithm, id): (&str, &str),
    uri: &Uri,
    query: &Params,
    body: &[u8],
) -> Result<Response, Response> {
    let pretty = checked(uri, query, &[])?;
    let registry = store::read(state).await?;
    let question = Question::Body { algorithm, body };
    let outputs = ask(&state.node, &registry, id, question).await?;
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
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answered(&state, ("remote", &id), &uri, &query, &body).await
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
    Path((algorithm, id)): Path<(String, String)>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    answered(&state, (&algorithm, &id), &uri, &query, &body).await
}
