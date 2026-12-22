//! Requests on a scroll go to the node that opened it (ADR 0094): its id names that node, so a client may continue
//! or free a scroll through any node, as with OpenSearch. Freeing `_all` frees every node's scrolls.

use std::sync::Arc;

use axum::{
    body::{Body, Bytes, to_bytes},
    extract::Request,
    http::{Method, StatusCode, request::Parts},
    response::{IntoResponse, Response},
};
use edgewit_cluster::Member;
use serde_json::{Value, json};

use crate::{
    cluster::route::{Context, forward, percent_decode, run_here, sum_into},
    contexts,
    error::OpenSearchError,
};

/// Runs a request on scrolls where they are.
pub async fn run(context: &Arc<Context>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let ids = ids_of(&parts, &body);
    if parts.method != Method::DELETE {
        let node = ids.first().and_then(|id| contexts::node_of(id));
        let Some(node) = node.filter(|node| *node != context.cluster.local.id) else {
            return run_here(context, rebuild(&parts, body)).await;
        };
        if let Some(member) = member(context, &node) {
            return forward(context, &member, rebuild(&parts, body)).await;
        }
        // A scroll on a node that left is gone.
        let number = ids.first().and_then(|id| contexts::scroll_id(id).ok());
        return OpenSearchError::from(contexts::missing(number.unwrap_or(0))).into_response();
    }
    if ids.iter().any(|id| id == "_all") {
        let state = context.cluster.state();
        let members: Vec<Member> = state.live_members().cloned().collect();
        let sends = members
            .iter()
            .map(|member| send(context, member, rebuild(&parts, body.clone())));
        return merged(futures_util::future::join_all(sends).await).await;
    }
    let mut groups: Vec<(Option<Member>, Vec<String>)> = Vec::new();
    for id in ids {
        let node = contexts::node_of(&id).filter(|node| *node != context.cluster.local.id);
        let member = match node {
            Some(node) => match member(context, &node) {
                Some(member) => Some(member),
                // A scroll on a node that left is gone.
                None => continue,
            },
            None => None,
        };
        let at = member.as_ref().map(|member| member.id.clone());
        match groups
            .iter_mut()
            .find(|(other, _)| other.as_ref().map(|member| member.id.clone()) == at)
        {
            Some((_, group)) => group.push(id),
            None => groups.push((member, vec![id])),
        }
    }
    if groups.iter().all(|(member, _)| member.is_none()) {
        return run_here(context, rebuild(&parts, body)).await;
    }
    let sends = groups.into_iter().map(|(member, ids)| {
        let mut request = rebuild(&parts, Bytes::from(json!({ "scroll_id": ids }).to_string()));
        *request.uri_mut() = "/_search/scroll".parse().unwrap_or_default();
        async move {
            match member {
                Some(member) => forward(context, &member, request).await,
                None => run_here(context, request).await,
            }
        }
    });
    merged(futures_util::future::join_all(sends).await).await
}

/// The ids a scroll request names: in the body, else in the path, else in the `scroll_id` parameter.
pub(super) fn ids_of(parts: &Parts, body: &[u8]) -> Vec<String> {
    let parsed: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    match parsed.get("scroll_id") {
        Some(Value::String(id)) => return vec![id.clone()],
        Some(Value::Array(ids)) => {
            return ids
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
        }
        _ => {}
    }
    let path = parts.uri.path().trim_start_matches('/');
    if let Some(ids) = path.strip_prefix("_search/scroll/") {
        return ids.split(',').map(percent_decode).collect();
    }
    let query = parts.uri.query().unwrap_or_default();
    query
        .split('&')
        .filter_map(|pair| pair.strip_prefix("scroll_id="))
        .map(percent_decode)
        .collect()
}

fn member(context: &Context, node: &str) -> Option<Member> {
    context
        .cluster
        .state()
        .live_members()
        .find(|member| member.id == node)
        .cloned()
}

async fn send(context: &Arc<Context>, member: &Member, request: Request) -> Response {
    if member.id == context.cluster.local.id {
        run_here(context, request).await
    } else {
        forward(context, member, request).await
    }
}

fn rebuild(parts: &Parts, body: Bytes) -> Request {
    let mut request = Request::new(Body::from(body));
    *request.method_mut() = parts.method.clone();
    *request.uri_mut() = parts.uri.clone();
    *request.headers_mut() = parts.headers.clone();
    *request.extensions_mut() = parts.extensions.clone();
    request
}

/// The nodes' answers to a free as one: the freed counts added, or the first failure.
async fn merged(answers: Vec<Response>) -> Response {
    let mut merged = json!({"succeeded": true, "num_freed": 0});
    for answer in answers {
        if !answer.status().is_success() {
            return answer;
        }
        let Ok(bytes) = to_bytes(answer.into_body(), usize::MAX).await else {
            continue;
        };
        if let Ok(Value::Object(mut other)) = serde_json::from_slice::<Value>(&bytes) {
            other.remove("succeeded");
            sum_into(&mut merged, Value::Object(other));
        }
    }
    (
        StatusCode::OK,
        [(
            axum::http::header::CONTENT_TYPE,
            "application/json; charset=UTF-8",
        )],
        merged.to_string(),
    )
        .into_response()
}
