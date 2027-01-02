//! Queries on `semantic` fields (ADR 0510). Their indices say which models are asked, and only the indices that the user may
//! search count, so this runs after users and roles are checked.

use std::sync::Arc;

use axum::{
    Extension, Router,
    body::to_bytes,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::engine::Engine;

use super::{KEY, Search, Which, answered_here, each_search, mappings};
use crate::{indexed_shapes::has_query, node::Node, params, security::Caller, sent_on};

pub(super) struct Context {
    pub engine: Arc<Engine>,
    pub node: Arc<Node>,
}

/// `router` behind this module and that for the mappings of such fields. Users and roles go outside it.
pub fn layer(router: Router, engine: Arc<Engine>, node: Arc<Node>) -> Router {
    let context = Arc::new(Context { engine, node });
    let router = mappings::layer(router, Arc::clone(&context));
    Router::new()
        .fallback_service(router)
        .layer(middleware::from_fn_with_state(context, take))
}

async fn take(
    State(context): State<Arc<Context>>,
    caller: Option<Extension<Caller>>,
    request: Request,
    next: Next,
) -> Response {
    if !has_query(request.uri().path()) {
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let text = match std::str::from_utf8(&body) {
        Ok(text) if body.windows(KEY.len()).any(|part| part == KEY) => text,
        _ => return next.run(Request::from_parts(parts, body.into())).await,
    };
    let query = sent_on::query(&parts.uri);
    let named = params::last(&query, "search_pipeline");
    let by = (&*context.node, caller.as_ref().map(|caller| &*caller.0.0));
    let engine = &*context.engine;
    let search = async |body, index: String| {
        let Some(search) = Search::of(body, Which::Semantic) else {
            return Ok(None);
        };
        let pipeline = match search.pipeline(engine, (named, &index)) {
            // What the queries are is known only when that has run: see [`super::resolved`].
            Ok(Some(pipeline)) if pipeline.asks_first() => return Ok(None),
            Ok(pipeline) => pipeline,
            // The search refuses it, as the pipeline of any other.
            Err(_) => return Ok(None),
        };
        let answered = answered_here(search, (engine, &index), pipeline.as_ref(), by).await;
        Ok(answered.map(|search| search.to_string()))
    };
    match each_search((&parts, text), search).await {
        Ok(changed) => {
            parts.headers.remove(header::CONTENT_LENGTH);
            next.run(Request::from_parts(parts, changed.into())).await
        }
        Err(refused) => refused,
    }
}
