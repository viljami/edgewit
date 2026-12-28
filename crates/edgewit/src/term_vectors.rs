//! `_termvectors` and `_mtermvectors` (ADR 0227): the words of documents. A request that names its document in the path is
//! answered by the node that has it. Any other is read by its endpoint ([`endpoints`]), and [`layer`] then asks for each of
//! its documents by path: so each goes to its node, and only as far as the caller may read its index.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/termvector/>
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/mtermvectors/>

pub mod endpoints;

use std::sync::Arc;

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Query, State},
    http::{HeaderValue, Method, StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::term_vectors::{ONLY_ASKED, Request};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::{filter_path, indexed_shapes::CLOSED, params, render, sm_jobs::encode};

type Params = Vec<(String, String)>;

/// How many documents are asked for at a time.
const AT_ONCE: usize = 8;

/// The URL parameters that go on to the request for one document. The endpoint has read the others.
const SENT_ON: [&str; 2] = ["preference", "realtime"];

/// What an endpoint of [`endpoints`] read, in the extensions of its answer.
#[derive(Debug, Clone)]
enum Read {
    One(Box<Request>),
    Several(Vec<Request>),
}

/// `router` behind this module. It goes outside users and roles, which check the request for each document.
pub fn layer(router: Router) -> Router {
    let reads = Arc::new(router.clone());
    Router::new()
        .fallback_service(router)
        .layer(middleware::from_fn_with_state(reads, run))
}

async fn run(
    State(reads): State<Arc<Router>>,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    let path = request.uri().path().trim_end_matches('/');
    if !path.ends_with("/_termvectors") && !path.ends_with("/_mtermvectors") {
        return next.run(request).await;
    }
    let (parts, body) = request.into_parts();
    let again = axum::extract::Request::from_parts(parts.clone(), body);
    let mut answer = next.run(again).await;
    let Some(read) = answer.extensions_mut().remove::<Read>() else {
        return answer;
    };
    let query =
        Query::<Params>::try_from_uri(&parts.uri).map_or_else(|_| Vec::new(), |Query(query)| query);
    let shown: Params = ["pretty", "filter_path"]
        .into_iter()
        .filter_map(|name| Some((name.to_owned(), params::last(&query, name)?.to_owned())))
        .collect();
    let requests = match read {
        Read::One(request) => {
            return answered(&reads, for_document(&parts, &query, &shown, &request)).await;
        }
        Read::Several(requests) => requests,
    };
    let sent: Vec<axum::extract::Request> = requests
        .iter()
        .map(|request| for_document(&parts, &query, &[], request))
        .collect();
    let answers = stream::iter(sent).map(|sent| answered(&reads, sent));
    let answers: Vec<Response> = answers.buffered(AT_ONCE).collect().await;
    let is_pretty = params::boolean(&query, "pretty").ok().flatten() == Some(true);
    let mut documents = Vec::new();
    for (request, answer) in requests.iter().zip(answers) {
        if answer.status() == StatusCode::UNAUTHORIZED {
            return answer;
        }
        let status = answer.status();
        let document = item(request, answer).await;
        // As in OpenSearch, a closed index fails them all.
        if document["error"]["type"] == CLOSED {
            let refused = json!({"error": document["error"], "status": status.as_u16()});
            return (status, render::json(&refused, is_pretty)).into_response();
        }
        documents.push(document);
    }
    let answer = render::json(&json!({"docs": documents}), is_pretty);
    match params::last(&query, "filter_path") {
        Some(paths) => filter_path::filtered(answer, paths, is_pretty).await,
        None => answer,
    }
}

async fn answered(reads: &Router, request: axum::extract::Request) -> Response {
    match reads.clone().oneshot(request).await {
        Ok(answer) => answer,
        Err(never) => match never {},
    }
}

/// Asks for the document of `request`, by its path.
pub(crate) fn for_document(
    parts: &Parts,
    query: &Params,
    shown: &[(String, String)],
    request: &Request,
) -> axum::extract::Request {
    let index = encode(request.index.as_deref().unwrap_or_default());
    let id = encode(request.id.as_deref().unwrap_or(ONLY_ASKED));
    let sent_on = SENT_ON.map(|name| (name, params::last(query, name).map(str::to_owned)));
    let own = [
        ("routing", request.routing.clone()),
        (
            "version",
            request.version.map(|version| version.to_string()),
        ),
        ("version_type", request.version_type.clone()),
    ];
    let shown = shown
        .iter()
        .map(|(name, value)| (name.as_str(), Some(value.clone())));
    let given: Vec<String> = sent_on
        .into_iter()
        .chain(own)
        .chain(shown)
        .filter_map(|(name, value)| Some(format!("{name}={}", encode(&value?))))
        .collect();
    let uri = format!("/{index}/_termvectors/{id}?{}", given.join("&"));
    let mut parts = parts.clone();
    parts.method = Method::GET;
    parts.uri = uri.parse().unwrap_or_default();
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::TRANSFER_ENCODING);
    let json = HeaderValue::from_static("application/json");
    parts.headers.insert(header::CONTENT_TYPE, json);
    let body = Body::from(request.asked.body().to_string());
    axum::extract::Request::from_parts(parts, body)
}

/// `answer` as an item of `_mtermvectors`.
async fn item(request: &Request, answer: Response) -> Value {
    let body = to_bytes(answer.into_body(), usize::MAX).await;
    let mut value: Value = body
        .ok()
        .and_then(|body| serde_json::from_slice(&body).ok())
        .unwrap_or_default();
    if value.get("error").is_none() {
        return value;
    }
    json!({"_index": request.index, "_id": request.id, "error": value["error"].take()})
}

#[cfg(test)]
mod tests;
