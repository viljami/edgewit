//! The coordinating node's side of a context over the nodes of a cluster (ADR 0094, ADR 0095): it opens a part on
//! each node holding a searched shard ([`super::held`]), searches every part, and frees them. Every shard keeps its
//! place among all the context's shards, so `_shard_doc` orders the hits of all nodes.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use axum::response::Response;
use edgewit_core::{engine::Engine, search::partial::ShardPartial};

use super::{
    Cluster,
    held::{self, Answer, Ask},
    search::{Lost, Plan, ShardSearch, Shards, failed, late::Left},
};
use crate::{
    contexts::{self, Context, Held},
    error::OpenSearchError,
    security::identity::Identity,
};

/// What a context's parts open with: the search (`shards` left empty), who may use them, how long they live, and
/// whether they are a scroll's.
pub struct Opening {
    pub search: ShardSearch,
    pub identity: Option<Identity>,
    pub owner: Option<String>,
    pub keep: Duration,
    pub scroll: bool,
}

impl Opening {
    /// What opens this on a node, over its `shards`, each at its place in `places`.
    fn ask(&self, shards: &Shards, places: &BTreeMap<(String, u32), usize>) -> Ask {
        Ask::Open {
            search: ShardSearch {
                shards: shards.clone(),
                ..self.search.clone()
            },
            places: shards
                .iter()
                .map(|shard| places.get(shard).copied().unwrap_or(0))
                .collect(),
            identity: self.identity.clone(),
            owner: self.owner.clone(),
            keep_ms: millis(self.keep),
            scroll: self.scroll,
        }
    }
}

/// Opens a part on each node of `plan`, and on the next copy's node for a shard a node does not hold, answering the parts and, for a scroll, the first page's partials. When a
/// node refuses, the parts already open are freed.
///
/// # Errors
///
/// The first node's error.
pub(crate) async fn open(
    (cluster, engine): (&Arc<Cluster>, &Arc<Engine>),
    mut plan: Plan,
    opening: Opening,
) -> Result<(Held, Vec<ShardPartial>), Response> {
    let places = places(&plan);
    let mut nodes = Vec::new();
    let mut partials = Vec::new();
    let mut refused = None;
    let mut round = plan.first();
    while !round.is_empty() {
        let mut lost = Vec::new();
        for (member, shards) in round {
            let ask = opening.ask(&shards, &places);
            match held::send((cluster, engine), &member, ask).await {
                Ok((
                    Answer::Opened {
                        number,
                        partials: mut more,
                    },
                    _,
                )) => {
                    nodes.push((member.id, number));
                    partials.append(&mut more);
                }
                Ok(_) => refused = Some(failed(500, "unexpected answer".to_owned())),
                Err(response) => match Lost::of(member.id, shards, response) {
                    Ok(shards) => lost.push(shards),
                    Err(response) => refused = Some(response),
                },
            }
            if refused.is_some() {
                break;
            }
        }
        round = match refused {
            None => plan.next(cluster, lost).await,
            Some(_) => Vec::new(),
        };
    }
    let held = Held {
        index: opening.search.index,
        body: opening.search.body,
        nodes,
        metas: plan.metas,
        failed: plan.failed,
    };
    if let Some(response) = refused {
        free(cluster, engine, &held).await;
        return Err(response);
    }
    Ok((held, partials))
}

/// Keeps `context`, which holds parts, answering its id; when it cannot be kept, its parts are freed.
///
/// # Errors
///
/// OpenSearch's 429 when too many are open here.
pub async fn keep(
    (cluster, engine): (&Arc<Cluster>, &Arc<Engine>),
    context: Context,
) -> Result<String, Response> {
    let held = context.held.clone();
    match cluster.contexts.insert(context) {
        Ok(id) => Ok(id),
        Err(err) => {
            if let Some(held) = &held {
                free(cluster, engine, held).await;
            }
            Err(OpenSearchError::from(err).into())
        }
    }
}

/// Runs `search` (with no shards named) on every part of `held`, after the sort values `after` (JSON) for a scroll,
/// or as `identity` may read them for a search of a point in time, renewing their keep-alive to `keep` when given. The parts are searched one after another in the time `left`.
/// Context `number` is the coordinating node's, for the error.
///
/// # Errors
///
/// `SearchContextMissingException` when a part expired or its node left, and the search's errors.
pub async fn page(
    (cluster, engine): (&Arc<Cluster>, &Arc<Engine>),
    (number, held): (u64, &Held),
    (search, left, identity): (&ShardSearch, &Left, Option<Identity>),
    after: Option<String>,
    keep: Option<Duration>,
) -> Result<Vec<ShardPartial>, Response> {
    let state = cluster.state();
    let mut partials = Vec::new();
    for (node, part) in &held.nodes {
        let Some(member) = state.live_members().find(|member| member.id == *node) else {
            return Err(OpenSearchError::from(contexts::missing(number)).into());
        };
        let search = ShardSearch {
            body: left.limit(search.body.clone()),
            ..search.clone()
        };
        let ask = match &identity {
            Some(identity) => Ask::PageAs {
                number: *part,
                search,
                identity: identity.clone(),
                keep_ms: keep.map(millis),
            },
            None => Ask::Page {
                number: *part,
                search,
                after: after.clone(),
                keep_ms: keep.map(millis),
            },
        };
        let (answer, late) = held::send((cluster, engine), member, ask).await?;
        left.stopped(late);
        if let Answer::Page(mut more) = answer {
            partials.append(&mut more);
        }
    }
    Ok(partials)
}

/// Frees the parts of `held`, answering how many shard contexts were freed.
pub async fn free(cluster: &Arc<Cluster>, engine: &Arc<Engine>, held: &Held) -> usize {
    let state = cluster.state();
    let mut freed = 0;
    for (node, number) in &held.nodes {
        let Some(member) = state.live_members().find(|member| member.id == *node) else {
            continue;
        };
        if let Ok((Answer::Freed(count), _)) =
            held::send((cluster, engine), member, Ask::Free(vec![*number])).await
        {
            freed += count;
        }
    }
    freed
}

fn millis(keep: Duration) -> u64 {
    u64::try_from(keep.as_millis()).unwrap_or(u64::MAX)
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
