//! Requests on a scroll or point in time go to the node that opened it (ADR 0094, ADR 0095): its id names that node,
//! so a client may use or free it through any node, as with OpenSearch. Listing or freeing `_all` runs on every node.

use std::sync::Arc;

use axum::{
    body::{Body, Bytes, to_bytes},
    extract::Request,
    http::{Method, StatusCode, request::Parts},
    response::{IntoResponse, Response},
};
use edgewit_cluster::Member;
use edgewit_core::sql::cursor::{self, Cursor};
use serde_json::{Value, json};

use crate::{
    cluster::route::{Context, forward, percent_decode, run_here, sum_into},
    contexts,
    error::OpenSearchError,
};

/// A `_search`: on the node of its point in time, if it searches one, else here.
pub async fn search(context: &Arc<Context>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let parsed: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    match parsed["pit"]["id"].as_str() {
        Some(id) => one(context, &parts, body.clone(), id).await,
        None => run_here(context, rebuild(&parts, body)).await,
    }
}

/// A SQL request: on the node of its cursor, if it has one, else here.
pub async fn sql(context: &Arc<Context>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let parsed: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let cursor = parsed["cursor"]
        .as_str()
        .and_then(|text| Cursor::decode(text).ok());
    let Some(id) = cursor.map(|cursor| cursor.scroll) else {
        return run_here(context, rebuild(&parts, body)).await;
    };
    if let Some(node) = contexts::node_of(&id)
        && member(context, &node).is_none()
    {
        // As the plugin answers a cursor whose scroll expired; one that is gone needs no closing.
        return if parts.uri.path().ends_with("/close") {
            crate::sql::closed()
        } else {
            crate::sql::refused(&cursor::expired(contexts::scroll_id(&id).unwrap_or(0)))
        };
    }
    one(context, &parts, body, &id).await
}

/// Runs a request on scrolls or points in time where they are.
pub async fn run(context: &Arc<Context>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let ids = ids_of(&parts, &body);
    let all = ids.iter().any(|id| id == "_all");
    if parts.method != Method::DELETE && !all {
        return match ids.first() {
            Some(id) => one(context, &parts, body.clone(), id).await,
            None => run_here(context, rebuild(&parts, body)).await,
        };
    }
    if all {
        let state = context.cluster.state();
        let members: Vec<Member> = state.live_members().cloned().collect();
        let sends = members
            .iter()
            .map(|member| send(context, Some(member), rebuild(&parts, body.clone())));
        return merged(futures_util::future::join_all(sends).await).await;
    }
    let mut groups: Vec<(Option<Member>, Vec<String>)> = Vec::new();
    for id in ids {
        let node = contexts::node_of(&id).filter(|node| *node != context.cluster.local.id);
        let member = match node {
            Some(node) => match member(context, &node) {
                Some(member) => Some(member),
                // A context on a node that left is gone.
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
    let (key, path) = if parts.uri.path().contains("point_in_time") {
        ("pit_id", "/_search/point_in_time")
    } else {
        ("scroll_id", "/_search/scroll")
    };
    let sends = groups.into_iter().map(|(member, ids)| {
        let mut request = rebuild(&parts, Bytes::from(json!({ key: ids }).to_string()));
        *request.uri_mut() = path.parse().unwrap_or_default();
        async move { send(context, member.as_ref(), request).await }
    });
    merged(futures_util::future::join_all(sends).await).await
}

/// Runs a request on the context `id` names: on its node.
async fn one(context: &Arc<Context>, parts: &Parts, body: Bytes, id: &str) -> Response {
    let node = contexts::node_of(id).filter(|node| *node != context.cluster.local.id);
    let Some(node) = node else {
        return run_here(context, rebuild(parts, body)).await;
    };
    if let Some(member) = member(context, &node) {
        return forward(context, &member, rebuild(parts, body)).await;
    }
    // A context on a node that left is gone.
    let number = contexts::scroll_id(id).or_else(|_| contexts::pit_id(id));
    OpenSearchError::from(contexts::missing(number.unwrap_or(0))).into_response()
}

/// The ids a request names: in the body, else in the path, else in the `scroll_id` parameter.
pub(super) fn ids_of(parts: &Parts, body: &[u8]) -> Vec<String> {
    let parsed: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    match parsed.get("scroll_id").or_else(|| parsed.get("pit_id")) {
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
    if let Some(ids) = path
        .strip_prefix("_search/scroll/")
        .or_else(|| path.strip_prefix("_search/point_in_time/"))
    {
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

/// Runs `request` on `member`, or here.
async fn send(context: &Arc<Context>, member: Option<&Member>, request: Request) -> Response {
    match member {
        Some(member) if member.id != context.cluster.local.id => {
            forward(context, member, request).await
        }
        _ => run_here(context, request).await,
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

/// The nodes' answers as one: counts added and lists joined, or the first failure.
async fn merged(answers: Vec<Response>) -> Response {
    let mut merged = Value::Null;
    for answer in answers {
        if !answer.status().is_success() {
            return answer;
        }
        let Ok(bytes) = to_bytes(answer.into_body(), usize::MAX).await else {
            continue;
        };
        if let Ok(other) = serde_json::from_slice::<Value>(&bytes) {
            if merged.is_null() {
                merged = other;
            } else {
                sum_into(&mut merged, other);
            }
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
