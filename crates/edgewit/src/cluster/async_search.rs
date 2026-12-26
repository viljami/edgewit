//! Requests on an asynchronous search go to the node that has it (ADR 0320): its id names that node, so a client may
//! read or delete it through any node, as with OpenSearch.

use std::{sync::Arc, time::Duration};

use axum::{
    extract::Request,
    response::{IntoResponse, Response},
};

use super::route::{Context, forward_for, run_here};
use crate::{async_search, error::OpenSearchError, params};

/// How long the node may take for the request beside the time that the request asks to wait.
const SPARE: Duration = Duration::from_secs(30);

/// Runs `request` on the search `id`.
pub async fn run(context: &Arc<Context>, request: Request, id: &str) -> Response {
    let node = async_search::node_of(id).filter(|node| *node != context.cluster.local.id);
    let Some(node) = node else {
        return run_here(context, request).await;
    };
    let state = context.cluster.state();
    let Some(member) = state.live_members().find(|member| member.id == node) else {
        // Its searches went with it.
        return OpenSearchError::from(async_search::missing(id)).into_response();
    };
    let query = request.uri().query().unwrap_or_default();
    let wait = query
        .split('&')
        .filter_map(|pair| pair.strip_prefix("wait_for_completion_timeout="))
        .find_map(params::duration)
        .unwrap_or_default();
    forward_for(context, member, request, wait.saturating_add(SPARE)).await
}
