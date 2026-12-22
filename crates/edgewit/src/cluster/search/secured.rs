//! A restricted user's searches in a cluster (ADR 0040): the coordinating node checks what it can before the fan-out
//! and sends the user's identity with each node's shards; each node rebuilds the user's privileges and applies their
//! document- and field-level security and field masking to its shards, as one node does for all of them. A node too
//! old to know [`PATH`] answers 404, so the search fails rather than run without the restrictions.

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use edgewit_core::restrict;
use serde::{Deserialize, Serialize};

use super::{Plan, ShardAnswer, ShardSearch, run_shards};
use crate::{
    cluster::route::Context,
    error::OpenSearchError,
    security::{
        identity::Identity,
        restrictions::{self, Reader},
    },
};

/// The transport endpoint of a restricted user's shard searches.
pub const PATH: &str = "/_cluster_internal/search_as";

/// A shard search and the user it runs as.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShardSearchAs {
    pub search: ShardSearch,
    pub identity: Identity,
}

/// Where `search` goes and what is sent: with `identity`, to [`PATH`] as that user.
pub(super) fn encode(
    search: ShardSearch,
    identity: Option<Identity>,
) -> (&'static str, postcard::Result<Vec<u8>>) {
    match identity {
        Some(identity) => (
            PATH,
            postcard::to_allocvec(&ShardSearchAs { search, identity }),
        ),
        None => ("/_cluster_internal/search", postcard::to_allocvec(&search)),
    }
}

/// Checks a search of `plan` by `reader` before it fans out, and gives `plan` the restricted mappings the reduce
/// needs. Nothing to do for a reader without restrictions.
///
/// # Errors
///
/// A restricted rollup index, a dls query that does not
/// parse, or what `raw` reads of a masked field.
pub(in crate::cluster) fn prepare(
    plan: &mut Plan,
    reader: &Reader,
    raw: &[u8],
) -> Result<(), OpenSearchError> {
    if !reader.restricts() {
        return Ok(());
    }
    let restrictions = reader.restrictions(plan.metas.values())?;
    let metas = std::mem::take(&mut plan.metas);
    plan.metas = metas
        .into_iter()
        .map(|(name, meta)| (name, restrict::restrict_meta(meta, &restrictions)))
        .collect();
    restrictions::refuse_rollups(plan.metas.values(), &restrictions)?;
    restrictions::refuse_masked(plan.metas.values(), raw)?;
    Ok(())
}

/// The transport endpoint: the query phase of a restricted user's shards on this node, as that user may read them.
pub async fn endpoint(State(context): State<Arc<Context>>, body: Bytes) -> Response {
    let Ok(asked) = postcard::from_bytes::<ShardSearchAs>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // Without the security layer the user's restrictions cannot be rebuilt: the search is refused, never run in full.
    let Some(layer) = context.cluster.security.get() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let reader = Reader::of(asked.identity.subject(layer));
    let engine = Arc::clone(&context.engine);
    let answer: Result<ShardAnswer, _> =
        tokio::task::spawn_blocking(move || run_shards(&engine, &asked.search, &reader)).await;
    match answer.map(|answer| postcard::to_allocvec(&answer)) {
        Ok(Ok(bytes)) => bytes.into_response(),
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
