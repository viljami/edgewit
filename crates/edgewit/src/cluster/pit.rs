//! Point in time over the nodes of a cluster (ADR 0095): the coordinating node opens a part on each node holding a
//! searched shard, pinned as it is now ([`super::parts`]), and a search of the point in time runs on every part and is
//! reduced as any search, as its own user may read it (ADR 0243). The shards keep their places, so `_shard_doc` and `search_after` page over all nodes.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use axum::response::Response;
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    search::{partial, request::SearchRequest},
};
use serde_json::{Value, json};

use super::{
    Cluster,
    parts::{self, Opening},
    search::{Gathered, ShardSearch, all_shards_failed, late::Left, plan, reduce, secured},
};
use crate::{
    contexts::{self, Context},
    error::OpenSearchError,
    preference::Preference,
    security::{identity::Identity, restrictions::Reader},
};

/// Opens a point in time over the shards and copies of `index` that `preference` asks for, answering `pit_id`, `_shards` and `creation_time`.
///
/// # Errors
///
/// A missing index, a node's refusal, and OpenSearch's 429 when too many are open here.
pub async fn create(
    (cluster, engine): (&Arc<Cluster>, &Arc<Engine>),
    index: &str,
    keep: Duration,
    preference: &Preference,
) -> Result<Value, Response> {
    let plan = plan(cluster, engine, index, &preference.only(), &preference.copy)
        .map_err(OpenSearchError::from)?;
    let shards = plan.shards();
    let opening = Opening {
        search: ShardSearch {
            index: index.to_owned(),
            body: Vec::new(),
            from: None,
            size: None,
            dfs: false,
            count: false,
            shards: Vec::new(),
            kept: None,
        },
        identity: None,
        owner: None,
        keep,
        scroll: false,
    };
    let (held, _) = parts::open((cluster, engine), plan, opening).await?;
    let failed = held.failed.len();
    if failed == shards && failed > 0 {
        return Err(all_shards_failed("create_pit", &held.failed));
    }
    let mut context = Context::open(Vec::new(), BTreeMap::new(), keep, None);
    context.held = Some(held);
    let created = context.created;
    let id = parts::keep((cluster, engine), context).await?;
    let shards =
        json!({"total": shards, "successful": shards - failed, "skipped": 0, "failed": failed});
    Ok(json!({"pit_id": id, "_shards": shards, "creation_time": created}))
}

/// Runs `parsed` (sent as `raw`, without `pit`) on point in time `number`, whose `context` holds parts on the nodes,
/// renewing their keep-alive to `keep` when given.
///
/// # Errors
///
/// `SearchContextMissingException` when a part expired or its node left, the search's errors, and a 400 for what a
/// point in time does not search in a cluster yet.
pub async fn search(
    (cluster, engine): (&Arc<Cluster>, &Arc<Engine>),
    number: u64,
    context: Context,
    (parsed, raw, reader): (SearchRequest, &[u8], &Reader),
    keep: Option<Duration>,
) -> Result<Value, Response> {
    let Some(mut held) = context.held else {
        return Err(OpenSearchError::from(contexts::missing(number)).into());
    };
    let expands = parsed
        .collapse
        .as_ref()
        .is_some_and(|collapse| !collapse.inner_hits.is_empty());
    if partial::needs_one_node(&parsed) || expands {
        return Err(OpenSearchError::from(IndexError::illegal_argument(
            "top_hits and collapse inner_hits are not available in a point in time search in a cluster \
             yet",
        ))
        .into());
    }
    secured::restrict(cluster, &mut held.metas, reader, raw)?;
    let search = ShardSearch {
        index: held.index.clone(),
        body: raw.to_vec(),
        from: i64::try_from(parsed.from).ok(),
        size: i64::try_from(parsed.size).ok(),
        dfs: parsed.dfs,
        count: false,
        shards: Vec::new(),
        kept: None,
    };
    let left = Left::to_find(parsed.timeout);
    let part = (number, &held);
    let asked = (&search, &left, Identity::restricted(reader));
    let partials = parts::page((cluster, engine), part, asked, None, keep).await?;
    let gathered = Gathered {
        partials,
        metas: held.metas,
        failed: held.failed,
        late: left.late(),
    };
    reduce(gathered, parsed).await
}
