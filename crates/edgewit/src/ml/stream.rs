//! Answers that come bit by bit (ADR 0375): `_plugins/_ml/models/{id}/_predict/stream`, and what an agent has its model say
//! while it runs.

use std::sync::{Arc, OnceLock};

use axum::{
    Extension,
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{Uri, header},
    response::{IntoResponse as _, Response},
};
use edgewit_agents::output;
use edgewit_ml::{Refusal, fields::Fields, predict::input, registry::Called};
use futures_util::stream;
use http_body_util::{BodyExt as _, Limited};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::{
    Params, checked,
    limits::Asking,
    parse,
    send::{MAX_ANSWER, failed, within},
    settings, store,
};
use crate::{error::OpenSearchError, node::Node, security::Caller, state::AppState};

/// How many events may wait for a client that reads slowly, before the model has to wait too.
const WAITING: usize = 64;

/// Whoever waits for an answer.
#[derive(Debug, Clone)]
pub(super) struct Listener {
    events: mpsc::Sender<Bytes>,
    /// The parts that every event begins with, once they are known.
    ids: Arc<OnceLock<Vec<Value>>>,
}

impl Listener {
    /// One, and the response that tells it everything.
    pub fn new() -> (Self, Response) {
        let (events, heard) = mpsc::channel(WAITING);
        let body = stream::unfold(heard, |mut heard| async {
            let event: Bytes = heard.recv().await?;
            Some((Ok::<_, std::convert::Infallible>(event), heard))
        });
        let headers = [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
        ];
        let ids = Arc::default();
        let response = (headers, Body::from_stream(body)).into_response();
        (Self { events, ids }, response)
    }

    /// Has every event from now on begin with `ids`.
    pub fn begin_with(&self, ids: Vec<Value>) {
        let _ = self.ids.set(ids);
    }

    async fn send(&self, event: &Value) -> Result<(), Refusal> {
        let event = Bytes::from(format!("data: {event}\n\n"));
        let sent = self.events.send(event).await;
        sent.map_err(|_| Refusal::status(499, "nobody waits for the answer any more"))
    }

    /// Tells it `parts` of an answer.
    ///
    /// # Errors
    ///
    /// It has gone.
    pub async fn show(&self, parts: Vec<Value>) -> Result<(), Refusal> {
        let mut all = self.ids.get().cloned().unwrap_or_default();
        all.extend(parts);
        self.send(&output::answer(&all)).await
    }

    /// Tells it the next `text` of the answer; after the last nothing comes.
    ///
    /// # Errors
    ///
    /// It has gone.
    pub async fn say(&self, text: &str, is_last: bool) -> Result<(), Refusal> {
        let map = json!({"content": text, "is_last": is_last});
        self.show(vec![json!({"name": "response", "dataAsMap": map})])
            .await
    }

    /// Tells it `why` there is no more. If it has gone, nobody needs to know.
    pub async fn fail(&self, why: &str) {
        let _ = self.send(&json!({"error": why})).await;
    }
}

/// Refuses a request while the cluster streams nothing.
pub(super) fn check_on(node: &Node) -> Result<(), Refusal> {
    if node.settings.is_on(settings::STREAMS) {
        return Ok(());
    }
    Err(settings::disabled("Streaming", settings::STREAMS))
}

/// Lets `listener` hear what the model that `call` names says to `body`, and gives the answer that the model would have given
/// at once, and whether it wants a tool to run.
///
/// # Errors
///
/// The model may not be called, or it breaks off.
pub(super) async fn ask(
    node: &Node,
    call: Asking<'_>,
    body: &Value,
    listener: &Listener,
) -> Result<(Fields, bool), Refusal> {
    let counts = &node.ml.counts;
    let algorithm = call.registry.model(call.model)?.algorithm();
    let _running = counts.begin();
    let said = heard(node, call, body, listener).await;
    counts.count(algorithm, Some(call.model), "predict", said.is_err());
    said
}

async fn heard(
    node: &Node,
    call: Asking<'_>,
    body: &Value,
    listener: &Listener,
) -> Result<(Fields, bool), Refusal> {
    let may_deploy = node.settings.is_on(settings::AUTO_DEPLOY);
    let Called::Connector(connector) = call.registry.called(call.model, may_deploy)? else {
        return Err(not_remote());
    };
    let input = input("remote", body)?;
    let plan = node.ml.planned(&node.settings, connector, &input)?;
    let (request, mut reader) = plan.streamed()?;
    node.ml.limits.check(call)?;
    let aws = connector.aws()?;
    let config = connector.client_config.clone().unwrap_or_default();
    let is_private = node.settings.is_on(settings::PRIVATE);
    let answer = node
        .ml
        .begin(&request, aws.as_ref(), &config, is_private)
        .await?;
    let status = answer.status();
    let mut body = Limited::new(answer.into_body(), MAX_ANSWER);
    let broken = |err: Box<dyn std::error::Error + Send + Sync>| failed(&err.to_string());
    if !status.is_success() {
        let all = within(&config, async { body.collect().await.map_err(broken) }).await?;
        let why = String::from_utf8_lossy(&all.to_bytes()).into_owned();
        return Err(Refusal::status(
            status.as_u16(),
            format!("Error from remote service: {why}"),
        ));
    }
    loop {
        let next = async { body.frame().await.transpose().map_err(broken) };
        let Some(frame) = within(&config, next).await? else {
            return Ok(reader.finish());
        };
        for text in reader.read(&frame.into_data().unwrap_or_default())? {
            listener.say(&text, false).await?;
        }
    }
}

fn not_remote() -> Refusal {
    Refusal {
        kind: "illegal_state_exception",
        ..Refusal::status(500, "Streaming is only supported for remote models")
    }
}

/// Handles `POST /_plugins/_ml/models/{id}/_predict/stream`: calls a model, whose answer comes as server-sent events while it
/// is written. What goes wrong from then on is an event too.
///
/// # Errors
///
/// 404 without the model, and 500 while streams are off or for a model that is not behind a connector.
#[utoipa::path(
    post,
    path = "/_plugins/_ml/models/{id}/_predict/stream",
    params(("id" = String, Path, description = "The model.")),
    responses(
        (status = 200, description = "What the model says, bit by bit."),
        (status = 400, description = "It cannot be used."),
        (status = 404, description = "No such model."),
        (status = 500, description = "Nothing is streamed.")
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
    checked(&uri, &query, &[])?;
    check_on(&state.node).map_err(OpenSearchError::from)?;
    let registry = store::read(&state).await?;
    let known = registry.model(&id).map_err(OpenSearchError::from)?;
    if known.algorithm() != "REMOTE" {
        return Err(OpenSearchError::from(not_remote()).into_response());
    }
    let body = parse(&body, "request body is required")?;
    let (listener, response) = Listener::new();
    tokio::spawn(async move {
        let call = Asking {
            registry: &registry,
            model: &id,
            user: caller.as_ref().map(|caller| caller.0.0.user.name.as_str()),
        };
        let told = match ask(&state.node, call, &body, &listener).await {
            // The whole call, which came in bits.
            Ok((answer, true)) if answer.contains_key("choices") => {
                listener.say(&json!(answer).to_string(), false).await
            }
            Ok(_) => Ok(()),
            Err(refusal) => return listener.fail(&refusal.reason).await,
        };
        if told.is_ok() {
            let _ = listener.say("", true).await;
        }
    });
    Ok(response)
}
