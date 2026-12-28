//! A scroll's next page, and what freeing it frees, wherever its parts are: what `/_search/scroll` and SQL's cursors
//! (ADR 0049) share.

use std::sync::Arc;

use axum::response::Response;
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    search::{self, pinned},
};
use serde_json::Value;

use super::{Holders, page};
use crate::{
    cluster::Cluster,
    contexts::{self, Context, Contexts},
    error::OpenSearchError,
    search::continuing,
    workload::admission,
};

/// The next page of the scroll `number`, here or over the nodes that hold its parts, its keep-alive renewed to
/// `keep_alive` when given.
///
/// # Errors
///
/// `SearchContextMissingException` for a scroll that expired or was freed, and the search's errors.
pub(crate) async fn page_of(
    Holders {
        contexts,
        engine,
        cluster,
        node,
    }: &Holders,
    number: u64,
    keep_alive: Option<std::time::Duration>,
) -> Result<Value, Response> {
    let asked = contexts.get(number).map(|context| context.asked);
    let joined = admission::joined(node, &asked.unwrap_or_default());
    let held = cluster
        .as_ref()
        .and_then(|_| contexts.touch(number, keep_alive))
        .filter(|context| context.held.is_some());
    if let (Some(cluster), Some(context)) = (cluster, held) {
        let fetched = crate::cluster::scroll::fetch((cluster, engine), number, context, keep_alive);
        return joined.run(fetched).await;
    }
    let contexts = Arc::clone(contexts);
    let fetched = continuing("", move || fetch(&contexts, number, keep_alive));
    joined
        .run(async { Ok(fetched.await?.map_err(OpenSearchError::from)?) })
        .await
}

fn fetch(
    contexts: &Contexts,
    number: u64,
    keep_alive: Option<std::time::Duration>,
) -> Result<Value, IndexError> {
    let Some(context) = contexts.touch(number, keep_alive) else {
        return Err(contexts::missing(number));
    };
    let Some(scroll) = &context.scroll else {
        return Err(contexts::missing(number));
    };
    let mut request = scroll.request.clone();
    request.search_after.clone_from(&scroll.after);
    let result = pinned::with(&context.pins, || search::search(&context.targets, &request))?;
    let (body, after) = page(result, scroll.sorted);
    if after.is_some() {
        contexts.advance(number, after);
    }
    Ok(body)
}

/// Frees the parts other nodes hold of the removed `context`: how many shard contexts are free now.
pub(crate) async fn freed_parts(
    (engine, cluster): (&Arc<Engine>, Option<&Arc<Cluster>>),
    context: &Context,
) -> usize {
    let there = match (cluster, &context.held) {
        (Some(cluster), Some(held)) => crate::cluster::parts::free(cluster, engine, held).await,
        _ => 0,
    };
    context.targets.len() + there
}
