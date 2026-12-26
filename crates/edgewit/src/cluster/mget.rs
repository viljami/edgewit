//! `_mget` in a cluster (ADR 0022): the coordinating node finds the node that holds each document's shard and
//! sends each node one `_mget` with its documents, all nodes at once. The documents come back in the request's
//! order. A body that does not parse runs here, so its error is the single node's.

use std::{collections::BTreeMap, sync::Arc};

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_cluster::{Member, state::ShardState};
use edgewit_core::{alias::routing::of_document, breaker};
use serde_json::{Map, Value, json};

use crate::error::OpenSearchError;

use super::route::{Context, forward, percent_decode, routing, run_here};

/// The documents of an `_mget` that go to one node (`None`: this node): the node, the documents' positions in the
/// request, and the documents.
type Group = (Option<Member>, Vec<usize>, Vec<Value>);

/// Runs an `_mget` request over the nodes.
pub async fn run(context: &Arc<Context>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let path = parts.uri.path().trim_start_matches('/');
    let default_index = path.split_once('/').map(|(index, _)| percent_decode(index));
    let Some(docs) = split(
        context,
        &body,
        (default_index.as_deref(), routing(&parts.uri)),
    )
    .filter(|docs| !docs.is_empty()) else {
        return run_here(context, Request::from_parts(parts, Body::from(body))).await;
    };
    let mut groups: BTreeMap<Option<String>, Group> = BTreeMap::new();
    for (position, (doc, node)) in docs.into_iter().enumerate() {
        let key = node.as_ref().map(|member| member.id.clone());
        let group = groups
            .entry(key)
            .or_insert_with(|| (node, Vec::new(), Vec::new()));
        group.1.push(position);
        group.2.push(doc);
    }
    let query = parts
        .uri
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    let sends = groups.into_values().map(|(node, positions, docs)| {
        let mut request = Request::new(Body::from(json!({ "docs": docs }).to_string()));
        *request.method_mut() = Method::POST;
        *request.uri_mut() = format!("/_mget{query}").parse().unwrap_or_default();
        *request.headers_mut() = parts.headers.clone();
        // Each part runs as the caller, so their document- and field-level security apply (ADR 0040).
        if let Some(caller) = parts.extensions.get::<crate::security::Caller>() {
            request.extensions_mut().insert(caller.clone());
        }
        request
            .headers_mut()
            .remove(axum::http::header::CONTENT_LENGTH);
        async move {
            let response = match &node {
                Some(member) if member.id != context.cluster.local.id => {
                    forward(context, member, request).await
                }
                _ => run_here(context, request).await,
            };
            (positions, response)
        }
    });
    let (mut items, mut held): (Vec<(usize, Value)>, Vec<_>) = (Vec::new(), Vec::new());
    for (positions, response) in futures_util::future::join_all(sends).await {
        if !response.status().is_success() {
            return response;
        }
        let Ok(bytes) = to_bytes(response.into_body(), usize::MAX).await else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        // As values, and as text again.
        match breaker::hold(3 * bytes.len(), "mget") {
            Ok(own) => held.push(own),
            Err(refused) => return OpenSearchError::from(refused).into_response(),
        }
        let Ok(Value::Object(answer)) = serde_json::from_slice::<Value>(&bytes) else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        let answered = answer
            .get("docs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        items.extend(positions.into_iter().zip(answered));
    }
    items.sort_by_key(|(position, _)| *position);
    let pretty = query.contains("pretty");
    let body = json!({ "docs": items.into_iter().map(|(_, item)| item).collect::<Vec<_>>() });
    let text = if pretty {
        serde_json::to_string_pretty(&body).unwrap_or_default()
    } else {
        body.to_string()
    };
    let mut response = Response::new(Body::from(text));
    response.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/json; charset=UTF-8"),
    );
    response
}

/// The documents of `body`, each with its index set and the node holding its shard, or `None` when the body is
/// not one this coordination understands (its error then comes from the node's own handler).
fn split(
    context: &Context,
    body: &[u8],
    (default_index, default_routing): (Option<&str>, Option<String>),
) -> Option<Vec<(Value, Option<Member>)>> {
    let Ok(Value::Object(body)) = serde_json::from_slice::<Value>(body) else {
        return None;
    };
    if body.len() != 1 {
        return None;
    }
    let docs: Vec<Map<String, Value>> = match (body.get("docs"), body.get("ids")) {
        (Some(Value::Array(docs)), None) => docs
            .iter()
            .map(|doc| doc.as_object().cloned())
            .collect::<Option<_>>()?,
        (None, Some(Value::Array(ids))) => ids
            .iter()
            .map(|id| {
                let mut doc = Map::new();
                doc.insert("_id".to_owned(), id.clone());
                Some(doc)
            })
            .collect::<Option<_>>()?,
        _ => return None,
    };
    let state = context.cluster.state();
    let catalog = context.engine.catalog();
    docs.into_iter()
        .map(|mut doc| {
            let index = match doc.get("_index") {
                Some(Value::String(index)) => index.clone(),
                None => default_index?.to_owned(),
                Some(_) => return None,
            };
            doc.insert("_index".to_owned(), Value::String(index.clone()));
            let Some(Value::String(id)) = doc.get("_id") else {
                return None;
            };
            let routing = match doc.get("routing") {
                Some(Value::String(routing)) if !routing.is_empty() => Some(routing.clone()),
                _ => default_routing.clone(),
            };
            let node = catalog
                .write_index(&index)
                .ok()
                .and_then(|name| catalog.get(&name))
                .and_then(|meta| {
                    let placement = meta.settings.placement();
                    let routing = of_document(&meta, &index, routing.as_deref()).ok()?;
                    let number = placement.shard(id, routing.as_deref());
                    match state.shard(&meta.uuid, number) {
                        ShardState::Started(member) => Some(member.clone()),
                        ShardState::Unassigned | ShardState::Initializing(_) => None,
                    }
                });
            Some((Value::Object(doc), node))
        })
        .collect()
}
