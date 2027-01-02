//! A restricted user's searches in a cluster (ADR 0040): the coordinating node checks what it can before the fan-out
//! and sends the user's identity with each node's shards; each node rebuilds the user's privileges and applies their
//! document- and field-level security and field masking to its shards, as one node does for all of them. A node too
//! old to know [`PATH`] answers 404, so the search fails rather than run without the restrictions.

use std::{collections::BTreeMap, sync::Arc};

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_core::{catalog::IndexMeta, restrict};
use serde::{Deserialize, Serialize};

use super::{
    Plan, ShardSearch,
    dfs::{self, Phase, Phased},
    run_shards,
};
use crate::{
    cluster::{Cluster, route::Context},
    error::OpenSearchError,
    security::{
        identity::Identity,
        restrictions::{self, Reader},
    },
};

/// The transport endpoint of a restricted user's shard searches.
pub const PATH: &str = "/_cluster_internal/search_as";

/// The first version whose nodes mask the values that scripts, suggesters, groups and their hits read (ADR 0521). With an
/// older node in the cluster, whatever reads the values of a masked field is refused.
const MASKS_SINCE: (u64, u64) = (39, 4);

/// A shard search and the user it runs as.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShardSearchAs {
    pub search: ShardSearch,
    pub identity: Identity,
}

/// Where `search` goes and what is sent: with `identity`, to [`PATH`] as that user, and a
/// `phase` of a search in two to [`dfs::PATH`].
pub(super) fn encode(
    search: ShardSearch,
    identity: Option<Identity>,
    phase: Phase,
) -> (&'static str, postcard::Result<Vec<u8>>) {
    match identity {
        identity if !matches!(phase, Phase::Alone) => {
            let phased = Phased {
                search,
                identity,
                phase,
            };
            (dfs::PATH, postcard::to_allocvec(&phased))
        }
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
    cluster: &Cluster,
    plan: &mut Plan,
    reader: &Reader,
    raw: &[u8],
) -> Result<(), OpenSearchError> {
    restrict(cluster, &mut plan.metas, reader, raw)
}

/// [`prepare`] for the searched indices `metas`.
///
/// # Errors
///
/// Those of [`prepare`].
pub(in crate::cluster) fn restrict(
    cluster: &Cluster,
    metas: &mut BTreeMap<String, IndexMeta>,
    reader: &Reader,
    raw: &[u8],
) -> Result<(), OpenSearchError> {
    if !reader.restricts() {
        return Ok(());
    }
    let restrictions = reader.restrictions(metas.values())?;
    *metas = std::mem::take(metas)
        .into_iter()
        .map(|(name, meta)| (name, restrict::restrict_meta(meta, &restrictions)))
        .collect();
    restrictions::refuse_rollups(metas.values(), &restrictions)?;
    let all_mask = cluster.state().all_have(MASKS_SINCE);
    restrictions::refuse_unmasked(metas.values(), raw, all_mask)?;
    Ok(())
}

/// What `identity` may read.
///
/// # Errors
///
/// 503 without the security layer: the user's restrictions cannot be rebuilt, so the search is refused, never run in
/// full.
pub(super) fn reader(context: &Context, identity: Identity) -> Result<Reader, StatusCode> {
    let layer = context.cluster.security.get();
    let layer = layer.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(Reader::of(identity.subject(layer)))
}

/// The transport endpoint: the query phase of a restricted user's shards on this node, as that user may read them.
pub async fn endpoint(
    State(context): State<Arc<Context>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Ok(mut asked) = postcard::from_bytes::<ShardSearchAs>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let reader = match reader(&context, asked.identity) {
        Ok(reader) => reader,
        Err(refused) => return refused.into_response(),
    };
    asked.search.kept = super::kept::read(&headers);
    let engine = Arc::clone(&context.engine);
    let indices = asked.search.index.clone();
    let search = move || run_shards(&engine, &asked.search, &Phase::Alone, &reader);
    super::respond(&indices, search).await
}
