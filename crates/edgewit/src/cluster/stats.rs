//! `_nodes/stats`, and the stats of asynchronous searches, in a cluster (ADR 0022): every node the request selects
//! reports its own entry, and the coordinating node joins them. (`_stats` runs on every data node and its counts add up: see
//! [`super::route::Kind::Broadcast`].)

use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::Value;

use super::route::{Context, forward, run_here, sum_into};

/// Where the stats of asynchronous searches are, by node.
const ASYNC_SEARCH: &str = "/_plugins/_asynchronous_search/_nodes";

/// Runs `_nodes[/{node_id}]/stats[/…]`, or `_plugins/_asynchronous_search[/_nodes/{node_id}]/stats`, on each node it
/// selects.
pub async fn nodes(context: &Arc<Context>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path().trim_start_matches('/');
    let segments: Vec<&str> = path.split('/').collect();
    let (base, filter, rest) = match segments.as_slice() {
        ["_nodes", "stats", rest @ ..] => ("/_nodes", None, rest),
        ["_nodes", filter, "stats", rest @ ..] => ("/_nodes", Some(*filter), rest),
        ["_plugins", _, "stats"] => (ASYNC_SEARCH, None, [].as_slice()),
        ["_plugins", _, "_nodes", filter, "stats"] => (ASYNC_SEARCH, Some(*filter), [].as_slice()),
        _ => return run_here(context, Request::from_parts(parts, body)).await,
    };
    let rest = rest
        .iter()
        .fold(String::new(), |path, segment| path + "/" + segment);
    let query = parts
        .uri
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    let cluster = &context.cluster;
    let manager = cluster.manager().map(|member| member.id);
    let state = cluster.state();
    let selected: Vec<_> = state
        .live_members()
        .filter(|member| {
            let is_manager = manager.as_ref() == Some(&member.id);
            filter.is_none_or(|list| {
                crate::nodes::selects_member(member, is_manager, &cluster.local.id, list)
            })
        })
        .cloned()
        .collect();
    let answers = futures_util::future::join_all(selected.iter().map(|member| {
        let mut request = Request::new(Body::empty());
        *request.method_mut() = parts.method.clone();
        *request.uri_mut() = format!("{base}/{}/stats{rest}{query}", member.id)
            .parse()
            .unwrap_or_default();
        *request.headers_mut() = parts.headers.clone();
        request.headers_mut().remove(header::CONTENT_LENGTH);
        async move {
            if member.id == cluster.local.id {
                run_here(context, request).await
            } else {
                forward(context, member, request).await
            }
        }
    }))
    .await;
    let mut merged: Option<Value> = None;
    let mut failed = 0;
    for answer in answers {
        if answer.status().is_client_error() {
            // A bad metric or parameter: this node's own answer to the request as sent, with its path.
            let mut request = Request::from_parts(parts, Body::empty());
            request.headers_mut().remove(header::CONTENT_LENGTH);
            return run_here(context, request).await;
        }
        let ok = answer.status().is_success();
        let Ok(bytes) = to_bytes(answer.into_body(), usize::MAX).await else {
            failed += 1;
            continue;
        };
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(value) if ok => match &mut merged {
                Some(merged) => sum_into(merged, value),
                None => merged = Some(value),
            },
            _ => failed += 1,
        }
    }
    let Some(mut merged) = merged else {
        // Nothing selected (or nobody answered): this node's own answer, with its errors.
        let mut request = Request::from_parts(parts, Body::empty());
        request.headers_mut().remove(header::CONTENT_LENGTH);
        return run_here(context, request).await;
    };
    merged["_nodes"]["total"] = (selected.len()).into();
    merged["_nodes"]["failed"] = failed.into();
    let pretty = query.contains("pretty");
    let text = if pretty {
        serde_json::to_string_pretty(&merged).unwrap_or_default()
    } else {
        merged.to_string()
    };
    let mut response = Response::new(Body::from(text));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json; charset=UTF-8"),
    );
    if failed > 0
        && merged["nodes"]
            .as_object()
            .is_none_or(serde_json::Map::is_empty)
    {
        *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
    }
    response.into_response()
}
