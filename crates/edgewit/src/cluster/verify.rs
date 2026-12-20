//! `POST /_snapshot/{repository}/_verify` in a cluster (ADR 0065): every live node checks that it can write to the
//! shared repository and read the file back, and the answer joins the nodes that could. The first node that cannot
//! answers for all.

use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Map, Value, json};

use super::route::{Context, forward, run_here};

/// Runs the verification on every live node.
pub async fn run(context: &Arc<Context>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let state = context.cluster.state();
    let answers = futures_util::future::join_all(state.live_members().map(|member| {
        let mut request = Request::new(Body::empty());
        *request.method_mut() = parts.method.clone();
        *request.uri_mut() = parts.uri.clone();
        *request.headers_mut() = parts.headers.clone();
        request.headers_mut().remove(header::CONTENT_LENGTH);
        async move {
            if member.id == context.cluster.local.id {
                run_here(context, request).await
            } else {
                forward(context, member, request).await
            }
        }
    }))
    .await;
    let mut nodes = Map::new();
    for answer in answers {
        if !answer.status().is_success() {
            return answer;
        }
        let Ok(bytes) = to_bytes(answer.into_body(), usize::MAX).await else {
            return StatusCode::BAD_GATEWAY.into_response();
        };
        if let Ok(Value::Object(mut body)) = serde_json::from_slice::<Value>(&bytes)
            && let Some(Value::Object(found)) = body.remove("nodes")
        {
            nodes.extend(found);
        }
    }
    crate::render::json(&json!({ "nodes": nodes }), false)
}
