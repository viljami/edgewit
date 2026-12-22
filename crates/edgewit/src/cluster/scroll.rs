//! Scroll over the nodes of a cluster (ADR 0094): the coordinating node opens a context on each node holding a
//! searched shard ([`super::held`]), reduces the nodes' pages as it reduces any search, and keeps where the scroll
//! stopped. Every shard is numbered over the whole scroll, so the `_shard_doc` tie-breaker orders all nodes' hits
//! and each page continues after the last hit sent.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use axum::response::Response;
use edgewit_core::{engine::Engine, search::request::SearchRequest};
use serde_json::Value;

use super::{
    Cluster,
    held::{self, Answer, Ask},
    search::{Gathered, Plan, ShardSearch, plan, reduce, secured},
};
use crate::{
    contexts::{self, Context, Held, Scroll},
    error::OpenSearchError,
    preference::Pick,
    security::{identity::Identity, restrictions::Reader},
};

/// Opens a scroll for `parsed` over `index` (sent as `raw`), owned by `owner` and read as `reader` may, and answers
/// its first page with `_scroll_id`.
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
) -> Result<Value, Response> {
    let mut plan = plan(cluster, engine, index, None, &Pick::Any).map_err(OpenSearchError::from)?;
    secured::prepare(&mut plan, reader, raw)?;
    let places = places(&plan);
    let search = ShardSearch {
        index: index.to_owned(),
        body: raw.to_vec(),
        from: Some(0),
        size: i64::try_from(parsed.size).ok(),
        dfs: parsed.dfs,
        count: false,
        shards: Vec::new(),
    };
    let identity = Identity::restricted(reader);
    let keep_ms = u64::try_from(keep.as_millis()).unwrap_or(u64::MAX);
    let mut nodes = Vec::new();
    let mut partials = Vec::new();
    let mut refused = None;
    for (member, shards) in plan.by_node.values() {
        let ask = Ask::Open {
            search: ShardSearch {
                shards: shards.clone(),
                ..search.clone()
            },
            places: shards
                .iter()
                .map(|shard| places.get(shard).copied().unwrap_or(0))
                .collect(),
            identity: identity.clone(),
            owner: owner.clone(),
            keep_ms,
        };
        match held::send((cluster, engine), member, ask).await {
            Ok(Answer::Opened {
                number,
                partials: mut more,
            }) => {
                nodes.push((member.id.clone(), number));
                partials.append(&mut more);
            }
            Ok(_) => refused = Some(super::search::failed(500, "unexpected answer".to_owned())),
            Err(response) => refused = Some(response),
        }
        if refused.is_some() {
            break;
        }
    }
    let held = Held {
        index: index.to_owned(),
        body: raw.to_vec(),
        nodes,
        metas: plan.metas,
        failed: plan.failed,
    };
    if let Some(response) = refused {
        free(cluster, engine, &held).await;
        return Err(response);
    }
    let sorted = crate::search::scroll::tie_break(&mut parsed);
    let gathered = Gathered {
        partials,
        metas: held.metas.clone(),
        failed: held.failed.clone(),
    };
    let mut body = reduce(gathered, parsed.clone()).await?;
    let after = crate::search::scroll::trim(&mut body, sorted);
    parsed.aggs = None;
    let scroll = Scroll {
        request: parsed,
        after,
        sorted,
    };
    let mut context = Context::open(Vec::new(), BTreeMap::new(), keep, Some(scroll));
    context.owner = owner;
    context.held = Some(held);
    let id = match cluster.contexts.insert(context.clone()) {
        Ok(id) => id,
        Err(err) => {
            if let Some(held) = &context.held {
                free(cluster, engine, held).await;
            }
            return Err(OpenSearchError::from(err).into());
        }
    };
    body["_scroll_id"] = Value::String(id);
    Ok(body)
}

/// Every shard's place among the shards of `plan`, by index uuid and shard number: ordered by index name and shard
/// number, as the reduce orders them.
fn places(plan: &Plan) -> BTreeMap<(String, u32), usize> {
    let name_of: BTreeMap<&str, &str> = plan
        .metas
        .values()
        .map(|meta| (meta.uuid.as_str(), meta.name.as_str()))
        .collect();
    let mut every: Vec<(&str, u32, &str)> = plan
        .by_node
        .values()
        .flat_map(|(_, shards)| shards.iter())
        .map(|(uuid, number)| {
            let name = name_of.get(uuid.as_str()).copied().unwrap_or("");
            (name, *number, uuid.as_str())
        })
        .collect();
    every.sort_unstable();
    every
        .into_iter()
        .enumerate()
        .map(|(place, (_, number, uuid))| ((uuid.to_owned(), number), place))
        .collect()
}

/// The next page of scroll `number`, whose `context` holds contexts on the nodes, renewing their keep-alive to
/// `keep` when given.
///
/// # Errors
///
/// `SearchContextMissingException` when a node's context expired or its node left, and the search's errors.
pub async fn fetch(
    (cluster, engine): (&Arc<Cluster>, &Arc<Engine>),
    number: u64,
    context: Context,
    keep: Option<Duration>,
) -> Result<Value, Response> {
    let (Some(held), Some(scroll)) = (context.held, context.scroll) else {
        return Err(OpenSearchError::from(contexts::missing(number)).into());
    };
    let size = i64::try_from(scroll.request.size).ok();
    let after = scroll
        .after
        .as_ref()
        .map(|after| Value::Array(after.clone()).to_string());
    let state = cluster.state();
    let mut partials = Vec::new();
    for (node, held_number) in &held.nodes {
        let Some(member) = state.live_members().find(|member| member.id == *node) else {
            return Err(OpenSearchError::from(contexts::missing(number)).into());
        };
        let ask = Ask::Page {
            number: *held_number,
            search: ShardSearch {
                index: held.index.clone(),
                body: held.body.clone(),
                from: Some(0),
                size,
                dfs: false,
                count: false,
                shards: Vec::new(),
            },
            after: after.clone(),
            keep_ms: keep.map(|keep| u64::try_from(keep.as_millis()).unwrap_or(u64::MAX)),
        };
        if let Answer::Page(mut more) = held::send((cluster, engine), member, ask).await? {
            partials.append(&mut more);
        }
    }
    let gathered = Gathered {
        partials,
        metas: held.metas,
        failed: held.failed,
    };
    let mut body = reduce(gathered, scroll.request).await?;
    let after = crate::search::scroll::trim(&mut body, scroll.sorted);
    if after.is_some() {
        cluster.contexts.advance(number, after);
    }
    Ok(body)
}

/// Frees the nodes' contexts of `held`, answering how many shard contexts were freed.
pub async fn free(cluster: &Arc<Cluster>, engine: &Arc<Engine>, held: &Held) -> usize {
    let state = cluster.state();
    let mut freed = 0;
    for (node, number) in &held.nodes {
        let Some(member) = state.live_members().find(|member| member.id == *node) else {
            continue;
        };
        if let Ok(Answer::Freed(count)) =
            held::send((cluster, engine), member, Ask::Free(vec![*number])).await
        {
            freed += count;
        }
    }
    freed
}
