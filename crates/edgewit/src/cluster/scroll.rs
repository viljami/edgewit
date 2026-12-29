//! Scroll over the nodes of a cluster (ADR 0094): the coordinating node opens a part on each node holding a searched
//! shard ([`super::parts`]), reduces the nodes' pages as it reduces any search, and keeps where the scroll stopped.
//! Each page continues after the last hit sent, which the `_shard_doc` tie-breaker places among all nodes' hits.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use axum::response::Response;
use edgewit_core::{engine::Engine, search::request::SearchRequest};
use serde_json::Value;

use super::{
    Cluster,
    parts::{self, Opening},
    search::{Gathered, ShardSearch, late::Left, plan, reduce, secured},
};
use crate::{
    contexts::{self, Context, Scroll},
    error::OpenSearchError,
    preference::Preference,
    security::{identity::Identity, restrictions::Reader},
};

/// Opens a scroll for `parsed` over the shards and copies of `index` that `preference` asks for (sent as `raw`), owned
/// by `owner` and read as `reader` may, and answers its first page with `_scroll_id`.
///
/// # Errors
///
/// Those of the search on any node, and OpenSearch's 429 when too many scrolls are open here.
pub async fn open(
    (cluster, engine, reader): (&Arc<Cluster>, &Arc<Engine>, &Reader),
    owner: Option<String>,
    (index, raw): (&str, &[u8]),
    mut parsed: SearchRequest,
    keep: Duration,
    preference: &Preference,
) -> Result<Value, Response> {
    let mut plan = plan(cluster, engine, index, &preference.only(), &preference.copy)
        .map_err(OpenSearchError::from)?;
    secured::prepare(cluster, &mut plan, reader, raw)?;
    let opening = Opening {
        search: search(index, raw, parsed.size, parsed.dfs),
        identity: Identity::restricted(reader),
        owner: owner.clone(),
        keep,
        scroll: true,
    };
    let (held, partials) = parts::open((cluster, engine), plan, opening).await?;
    let sorted = crate::search::scroll::tie_break(&mut parsed);
    let gathered = Gathered {
        partials,
        metas: held.metas.clone(),
        failed: held.failed.clone(),
        late: false,
    };
    let reduced = reduce(gathered, parsed.clone()).await;
    let mut body = match reduced {
        Ok(body) => body,
        Err(response) => {
            parts::free(cluster, engine, &held).await;
            return Err(response);
        }
    };
    let after = crate::search::scroll::trim(&mut body, sorted);
    parsed.aggs = None;
    let scroll = Scroll {
        request: parsed,
        after,
        sorted,
    };
    let mut context = Context::open(Vec::new(), BTreeMap::new(), keep, Some(scroll));
    context.owner = owner;
    context.asked.clone_from(&held.index);
    context.held = Some(held);
    body["_scroll_id"] = Value::String(parts::keep((cluster, engine), context).await?);
    Ok(body)
}

/// A scroll page's search of `index`: `size` hits from the first, with the body `raw`.
fn search(index: &str, raw: &[u8], size: u64, dfs: bool) -> ShardSearch {
    ShardSearch {
        index: index.to_owned(),
        body: raw.to_vec(),
        from: Some(0),
        size: i64::try_from(size).ok(),
        dfs,
        count: false,
        shards: Vec::new(),
        kept: None,
    }
}

/// The next page of scroll `number`, whose `context` holds parts on the nodes, renewing their keep-alive to `keep`
/// when given.
///
/// # Errors
///
/// `SearchContextMissingException` when a part expired or its node left, and the search's errors.
pub async fn fetch(
    (cluster, engine): (&Arc<Cluster>, &Arc<Engine>),
    number: u64,
    context: Context,
    keep: Option<Duration>,
) -> Result<Value, Response> {
    let (Some(held), Some(scroll)) = (context.held, context.scroll) else {
        return Err(OpenSearchError::from(contexts::missing(number)).into());
    };
    let search = search(&held.index, &held.body, scroll.request.size, false);
    let after = scroll
        .after
        .as_ref()
        .map(|after| Value::Array(after.clone()).to_string());
    let left = Left::to_find(None);
    let part = (number, &held);
    let partials =
        parts::page((cluster, engine), part, (&search, &left, None), after, keep).await?;
    let gathered = Gathered {
        partials,
        metas: held.metas,
        failed: held.failed,
        late: false,
    };
    let mut body = reduce(gathered, scroll.request).await?;
    let after = crate::search::scroll::trim(&mut body, scroll.sorted);
    if after.is_some() {
        cluster.contexts.advance(number, after);
    }
    Ok(body)
}
