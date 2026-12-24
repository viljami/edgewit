//! Writing the metrics of a request through the node's API.

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{Method, StatusCode, Uri, header::CONTENT_TYPE, request::Parts},
    response::Response,
};
use edgewit_core::engine::Engine;
use edgewit_metrics::{Document, Tally};
use serde::Deserialize;
use serde_json::Value;
use tower::ServiceExt;

use super::{
    Api, Refusal,
    batch::Batch,
    body::{self, Coding},
    template,
};
use crate::{
    auto_create,
    node::Node,
    pressure::{FromClient, Held},
    security::Caller,
    sm_jobs::encode,
    state::AppState,
};

/// Takes a document.
pub type Sink<'a> = &'a mut dyn FnMut(&Document<'_>) -> Result<(), Refusal>;

/// Writes the metrics of one request.
pub struct Writer {
    engine: Arc<Engine>,
    node: Arc<Node>,
    api: Api,
    target: String,
    /// The request's parameters, which are those of `_bulk`.
    query: String,
    caller: Option<Caller>,
    from_client: Option<FromClient>,
}

impl Writer {
    pub fn new(state: &AppState, api: Api, target: &str, request: &Parts) -> Self {
        Self {
            engine: Arc::clone(&state.engine),
            node: Arc::clone(&state.node),
            api,
            target: target.to_owned(),
            query: request
                .uri
                .query()
                .map(|query| format!("?{query}"))
                .unwrap_or_default(),
            caller: request.extensions.get().cloned(),
            from_client: request.extensions.get().copied(),
        }
    }

    /// Reads `body` and writes the documents that `documents` makes of it. The tally counts the data points that were
    /// not stored, besides those that already were.
    ///
    /// # Errors
    ///
    /// When nothing was stored, or when a part was not that may be if the request is sent again: that is safe, for
    /// what is stored already is not stored twice.
    pub async fn store(
        &self,
        coding: Coding,
        body: Body,
        documents: impl FnOnce(&[u8], Sink<'_>) -> Result<Tally, Refusal> + Send + 'static,
    ) -> Result<Tally, Refusal> {
        let bytes = body::read(body).await?;
        let max = usize::try_from(self.node.max_content_length).unwrap_or(usize::MAX);
        let held = self.node.pressure.hold();
        let target = self.target.clone();
        let turn = Arc::clone(&self.api.turns).acquire_owned().await;
        let made = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            let plain = coding.decode(bytes, max, |more| {
                held.add(u64::try_from(more).unwrap_or(u64::MAX))?;
                Ok(())
            })?;
            let mut batch = Batch::new(target, max, held);
            let tally = documents(&plain, &mut |document| batch.add(document))?;
            Ok::<_, Refusal>((batch, tally))
        });
        let (batch, mut tally) = match made.await {
            Ok(made) => made?,
            Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
        };
        let (lines, held) = batch.into_parts();
        let held = Arc::new(held);
        if lines.is_empty() {
            return Ok(tally);
        }
        self.prepare().await?;
        let path = format!("/_bulk{}", self.query);
        let answer = self.call(Method::POST, &path, lines, Some(&held)).await?;
        read_items(&answer, &mut tally)?;
        Ok(tally)
    }

    /// Gives a target that this request creates its mapping: a template of its own, unless one matches the name.
    async fn prepare(&self) -> Result<(), Refusal> {
        let wanted = self.engine.is_recovered()
            && edgewit_core::name::validate(&self.target).is_ok()
            && auto_create::wanted(&self.engine, &self.node.settings, &self.target);
        if !wanted
            || self
                .engine
                .templates()
                .matching(&self.target, false)?
                .is_some()
        {
            return Ok(());
        }
        let name = encode(&template::name(&self.target));
        let body = template::body(&self.target)
            .map_err(|err| Refusal::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
        let body = body.to_string().into_bytes();
        self.call(Method::PUT, &format!("/_index_template/{name}"), body, None)
            .await?;
        Ok(())
    }

    /// The answer to a request that this one's client is allowed to make. A write counts what its pipelines make of the
    /// documents in `held`, as that of any client does.
    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Vec<u8>,
        held: Option<&Arc<Held>>,
    ) -> Result<Vec<u8>, Refusal> {
        let uri: Uri = path
            .parse()
            .map_err(|err| Refusal::from(format!("[{path}] is no path: {err}")))?;
        let mut request = Request::new(Body::from(body));
        *request.method_mut() = method;
        *request.uri_mut() = uri;
        let json = axum::http::HeaderValue::from_static("application/json");
        request.headers_mut().insert(CONTENT_TYPE, json);
        if let Some(caller) = &self.caller {
            request.extensions_mut().insert(caller.clone());
        }
        if let Some(from_client) = self.from_client {
            request.extensions_mut().insert(from_client);
        }
        if let Some(held) = held {
            request.extensions_mut().insert(Arc::clone(held));
        }
        let response: Response = match self.api.router.clone().oneshot(request).await {
            Ok(response) => response,
            Err(never) => match never {},
        };
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .map_err(|err| Refusal::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
        if status.is_success() {
            return Ok(body.into());
        }
        let answer: Value = serde_json::from_slice(&body).unwrap_or_default();
        let reason = answer["error"]["reason"].as_str();
        Err(Refusal::new(status, reason.unwrap_or("the write failed")))
    }
}

/// What a `_bulk` answers, as far as it matters here.
#[derive(Deserialize)]
struct Answer {
    items: Vec<BTreeMap<String, Item>>,
}

#[derive(Deserialize)]
struct Item {
    status: u16,
    #[serde(default)]
    error: Value,
}

/// Adds the documents that `answer` says were refused to `tally`. One that conflicts is there already.
///
/// # Errors
///
/// When one of them was refused for a reason that passes.
fn read_items(answer: &[u8], tally: &mut Tally) -> Result<(), Refusal> {
    let answer: Answer = serde_json::from_slice(answer).map_err(|err| {
        let reason = format!("the write was answered with something else: {err}");
        Refusal::new(StatusCode::INTERNAL_SERVER_ERROR, reason)
    })?;
    for item in answer.items.into_iter().flat_map(BTreeMap::into_values) {
        let reason = || item.error["reason"].as_str().unwrap_or("the write failed");
        match item.status {
            200..300 | 409 => {}
            429 => return Err(Refusal::new(StatusCode::TOO_MANY_REQUESTS, reason())),
            500.. => return Err(Refusal::new(StatusCode::SERVICE_UNAVAILABLE, reason())),
            _ => tally.reject(reason()),
        }
    }
    Ok(())
}

/// The time now, in nanoseconds after 1970.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_nanos()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests;
