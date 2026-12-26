//! `neural` queries (ADR 0341). The text of each goes to its model before the search runs, by a `_predict` of its own that
//! goes the way of any other, so only as far as the caller may use models. A `knn` query with the vector then takes the place
//! of the query. The search goes on with that, or with why there is no vector.

use std::sync::Arc;

use axum::{
    Router,
    body::{Bytes, to_bytes},
    extract::{Request, State},
    http::{Method, StatusCode, header, header::HeaderValue, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    engine::Engine,
    json_tree,
    search::neural::{self, Neural},
};
use futures_util::{StreamExt as _, stream};
use serde_json::{Map, Value, json};
use tower::ServiceExt;

use crate::{
    error::OpenSearchError,
    indexed_shapes::{has_query, named_by, target},
    limits::is_too_large,
    params,
    search::piped::Asked,
    sent_on,
    sm_jobs::encode,
};

/// What a body has that this module changes.
const KEY: &[u8] = b"\"neural\"";

/// How many models one search asks at once.
const AT_ONCE: usize = 8;

/// What `_predict` says of a model that is not there. A query names the model too.
const NO_MODEL: &str = "Failed to find model";

/// The vector that a model made, or the type of the error, its reason and its status.
type Answer = Result<Value, (String, String, u16)>;

struct Context {
    router: Router,
    engine: Arc<Engine>,
}

/// `router` behind this module. It goes outside users and roles, which check each call of a model.
pub fn layer(router: Router, engine: Arc<Engine>) -> Router {
    let context = Arc::new(Context {
        router: router.clone(),
        engine,
    });
    Router::new()
        .fallback_service(router)
        .layer(middleware::from_fn_with_state(context, take))
}

async fn take(State(context): State<Arc<Context>>, request: Request, next: Next) -> Response {
    if !has_query(request.uri().path()) {
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    let body = match to_bytes(body, usize::MAX).await {
        Ok(body) => body,
        Err(error) if is_too_large(&error) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let text = match std::str::from_utf8(&body) {
        Ok(text) if body.windows(KEY.len()).any(|part| part == KEY) => text,
        _ => return next.run(Request::from_parts(parts, body.into())).await,
    };
    match context.rewritten(&parts, text).await {
        Ok(changed) => {
            parts.headers.remove(header::CONTENT_LENGTH);
            next.run(Request::from_parts(parts, changed.into())).await
        }
        Err(unauthorized) => unauthorized,
    }
}

/// The `neural` queries of one search, in the order in which [`neural::each`] finds them.
struct Search {
    body: Value,
    found: Vec<Result<Neural, OpenSearchError>>,
}

impl Search {
    /// `None` for one that has none, or a wrong one: the search itself refuses that.
    fn read(text: &str) -> Option<Self> {
        let mut body: Value = serde_json::from_str(text).ok()?;
        let mut found = Vec::new();
        neural::each(&mut body, &mut |query| {
            let node = json_tree::parse(&query[neural::NAME].to_string()).ok();
            found.push(node.and_then(|node| Neural::read(&node).ok()));
        });
        let found: Vec<_> = found
            .into_iter()
            .map(|read| read.map(Ok))
            .collect::<Option<_>>()?;
        (!found.is_empty()).then_some(Self { body, found })
    }

    /// Gives the queries without a model the one of the search's pipeline; whether every query is right then.
    fn complete(&mut self, engine: &Engine, named: Option<&str>, index: &str) -> bool {
        let own = self.body.get("search_pipeline").cloned();
        let index = (!index.is_empty()).then_some(index);
        let mut pipeline = None;
        for found in &mut self.found {
            let Ok(neural) = found else { continue };
            if neural.model.is_none() {
                let asked = || Asked {
                    named,
                    own: own.clone().filter(|own| own.is_object() || own.is_string()),
                    index,
                    routing: None,
                };
                let pipeline = pipeline.get_or_insert_with(|| asked().pipeline(engine));
                let given = match pipeline {
                    Ok(Some(pipeline)) => pipeline.model_for(&neural.field).map_err(Into::into),
                    Ok(None) => Ok(None),
                    Err(refused) => Err(refused.clone()),
                };
                match given {
                    Ok(model) => neural.model = model,
                    Err(refused) => {
                        *found = Err(refused);
                        continue;
                    }
                }
            }
            if neural.check().is_err() {
                return false;
            }
        }
        true
    }
}

impl Context {
    /// `text`, the body of the request of `parts`, with the vectors of its queries; the answer to a caller who is not known.
    async fn rewritten(&self, parts: &Parts, text: &str) -> Result<String, Response> {
        let query = sent_on::query(&parts.uri);
        let named = params::last(&query, "search_pipeline");
        let of_all = target(parts.uri.path());
        if !parts.uri.path().ends_with("/_msearch") {
            let changed = self.search(parts, text, (named, &of_all)).await?;
            return Ok(changed.unwrap_or_else(|| text.to_owned()));
        }
        let mut lines: Vec<String> = Vec::new();
        for (at, line) in text.split('\n').enumerate() {
            let mut changed = None;
            if at % 2 == 1 {
                // The line before a search names its indices.
                let index = named_by(&lines[at - 1]).unwrap_or_else(|| of_all.clone());
                changed = self.search(parts, line, (named, &index)).await?;
            }
            lines.push(changed.unwrap_or_else(|| line.to_owned()));
        }
        Ok(lines.join("\n"))
    }

    /// The search `text` with its vectors; `None` when it stays as it is.
    async fn search(
        &self,
        parts: &Parts,
        text: &str,
        (named, index): (Option<&str>, &str),
    ) -> Result<Option<String>, Response> {
        let Some(mut search) = Search::read(text) else {
            return Ok(None);
        };
        if !search.complete(&self.engine, named, index) {
            return Ok(None);
        }
        // Each text once, however many queries have it.
        let mut asked: Vec<Neural> = Vec::new();
        for neural in search.found.iter().flatten() {
            if !asked.iter().any(|other| is_same(other, neural)) {
                asked.push(neural.clone());
            }
        }
        let answers = asked.iter().map(|neural| {
            let model = neural.model.clone().unwrap_or_default();
            let call = call(parts, neural, &model);
            vector(self.router.clone(), model, call)
        });
        let answers: Vec<_> = answers.collect();
        let answers: Vec<_> = stream::iter(answers).buffered(AT_ONCE).collect().await;
        let answers = answers.into_iter().collect::<Result<Vec<Answer>, _>>()?;
        let mut found = search.found.iter();
        neural::each(&mut search.body, &mut |query| match found.next() {
            Some(Ok(neural)) => {
                let at = asked.iter().position(|other| is_same(other, neural));
                match at.map(|at| &answers[at]) {
                    Some(Ok(vector)) => neural.nearest(query, vector.clone()),
                    Some(Err((kind, reason, status))) => {
                        neural::refuse(query, (kind, reason, *status));
                    }
                    None => {}
                }
            }
            Some(Err(refused)) => {
                let (kind, reason) = refused.said();
                neural::refuse(query, (kind, reason, refused.status().as_u16()));
            }
            None => {}
        });
        Ok(Some(search.body.to_string()))
    }
}

/// The call of `model` with the text of `neural`, as the caller of `parts`.
fn call(parts: &Parts, neural: &Neural, model: &str) -> Request {
    let uri = format!("/_plugins/_ml/_predict/text_embedding/{}", encode(model));
    // A text and its image are one input, in this order.
    let docs = [
        neural.text.clone().map(Value::from).or(Some(Value::Null)),
        neural.image.clone().map(Value::from),
    ];
    let docs: Vec<Value> = docs.into_iter().flatten().collect();
    let body = json!({"text_docs": docs, "return_number": true, "target_response": ["sentence_embedding"],
        "parameters": {"content_type": "query"}});
    let mut parts = parts.clone();
    parts.method = Method::POST;
    parts.headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    sent_on::request(parts, &uri, Bytes::from(body.to_string()))
}

/// What `model` answers to `call`; the answer to a caller who is not known.
async fn vector(router: Router, model: String, call: Request) -> Result<Answer, Response> {
    let answer = match router.oneshot(call).await {
        Ok(answer) => answer,
        Err(never) => match never {},
    };
    let (parts, body) = answer.into_parts();
    let body = to_bytes(body, usize::MAX).await.unwrap_or_default();
    let mut answer: Map<String, Value> = serde_json::from_slice(&body).unwrap_or_default();
    let error = answer.get("error").unwrap_or(&Value::Null);
    let part = |name: &str| error[name].as_str().unwrap_or_default();
    // The server of a model may answer 401 too, which is no word on the caller.
    if parts.status == StatusCode::UNAUTHORIZED && part("type") != "status_exception" {
        return Err(Response::from_parts(parts, body.into()));
    }
    if !error.is_null() {
        let mut reason = part("reason").to_owned();
        if parts.status == StatusCode::NOT_FOUND && reason == NO_MODEL {
            reason = format!("{NO_MODEL} with the provided model id: {model}");
        }
        return Ok(Err((
            part("type").to_owned(),
            reason,
            parts.status.as_u16(),
        )));
    }
    let results = answer.get_mut("inference_results");
    let first = results.and_then(|results| results.pointer_mut("/0/output/0/data"));
    Ok(first.map(Value::take).filter(Value::is_array).ok_or_else(|| {
            (
                "illegal_state_exception".to_owned(),
                "the model's answer has no vector: its connector needs a post_process_function that finds it".to_owned(),
                StatusCode::INTERNAL_SERVER_ERROR.as_u16(),
            )
        }))
}

/// Whether a model says the same to both.
fn is_same(one: &Neural, other: &Neural) -> bool {
    (&one.model, &one.text, &one.image) == (&other.model, &other.text, &other.image)
}

#[cfg(test)]
mod tests;
