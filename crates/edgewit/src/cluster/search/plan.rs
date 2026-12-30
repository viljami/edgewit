//! Which node searches each shard: the copy a search reads it from, and the next copy when that one is not there
//! (ADR 0137).

use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    time::Duration,
};

use axum::response::Response;
use edgewit_cluster::{ClusterState, Member};
use edgewit_core::{catalog::IndexMeta, engine::Engine, error::IndexError, settings::Level};
use tokio::time::Instant;

use super::failed::{Elsewhere, FailedShard, Refusal, elsewhere};
use crate::{
    adaptive::Ranks,
    cluster::Cluster,
    cluster_settings::{ADAPTIVE, STRICT_SEARCH},
    nodes::selects_member,
    preference::{Candidate, Only, Pick, Preference},
    search::shard_count,
    weighted::Shares,
};

/// How long a search looks for a copy of a shard that none of the nodes it asked holds: a node may know the newest
/// cluster state a moment before the others, or before it holds the shards that state gives it.
const PATIENCE: Duration = Duration::from_secs(2);

/// How long it waits before it asks the same nodes again.
const PAUSE: Duration = Duration::from_millis(50);

/// Shards by index uuid and number.
pub(crate) type Shards = Vec<(String, u32)>;

/// The nodes to ask, each with the shards to ask it for.
type Round = Vec<(Member, Shards)>;

/// What a node was asked for and another copy may answer.
pub(crate) struct Lost {
    node: String,
    shards: Shards,
    why: Elsewhere,
}

impl Lost {
    /// The `shards` that `node` was asked for when it gave `response`.
    ///
    /// # Errors
    ///
    /// `response`, when no other copy would answer otherwise.
    pub(crate) fn of(node: String, shards: Shards, response: Response) -> Result<Self, Response> {
        match elsewhere(&response).cloned() {
            Some(why) => Ok(Self { node, shards, why }),
            None => Err(response),
        }
    }
}

/// The shards of a search, by the node of the copy each is read from, and the ones without a copy to read.
pub(crate) struct Plan {
    /// Shards by the node to ask for them.
    pub(crate) by_node: BTreeMap<String, (Member, Shards)>,
    pub(crate) failed: Vec<FailedShard>,
    pub(crate) metas: BTreeMap<String, IndexMeta>,
    /// Whether some shard is read from a replica.
    pub(super) replicas: bool,
    choice: Choice,
}

/// How a search chooses among a shard's copies.
struct Choice {
    pick: Pick,
    turn: usize,
    /// The order of the copies of a search without a preference, unless `cluster.routing.use_adaptive_replica_selection`
    /// is off.
    ranks: Option<Ranks>,
    /// How the weights of the nodes share the copies, which comes before `ranks`.
    shares: Option<Shares>,
    /// `cluster.routing.search_replica.strict`.
    strict: bool,
    /// The copies that were not there: node id, index uuid and shard number.
    missing: BTreeSet<(String, String, u32)>,
    /// The last refusal of each shard, by index uuid and number.
    refusals: BTreeMap<(String, u32), Refusal>,
    /// When the search stops looking for a copy, once one was not there.
    until: Option<Instant>,
}

impl Choice {
    /// The node of the copy to read shard `number` of index `uuid` from, and whether that is the primary.
    fn copy<'a>(
        &mut self,
        state: &'a ClusterState,
        local: &str,
        (uuid, number): (&str, u32),
    ) -> Option<(&'a Member, bool)> {
        let copies = state.copies(uuid, number)?;
        let primary = copies.primary.iter().map(|node| Candidate {
            node,
            primary: true,
            search: false,
        });
        let replicas = copies
            .replicas
            .iter()
            .filter(|node| copies.in_sync.contains(*node))
            .map(|node| Candidate {
                node,
                primary: false,
                search: false,
            });
        let search = copies.search.started.iter().map(|node| Candidate {
            node,
            primary: false,
            search: true,
        });
        let index = state.metadata.indices.get(uuid);
        // A search that asks for no copy leaves the others to the writes.
        let apart = self.strict
            && self.pick == Pick::Any
            && index.is_some_and(|index| index.search.copies > 0);
        let candidates: Vec<Candidate<'_>> = primary
            .chain(replicas)
            .chain(search)
            .filter(|copy| copy.search || !apart)
            .filter(|copy| state.live.contains(copy.node))
            .filter(|copy| {
                let copy = (copy.node.to_owned(), uuid.to_owned(), number);
                !self.missing.contains(&copy)
            })
            .collect();
        let ranks = self.ranks.as_mut().filter(|_| self.pick == Pick::Any);
        let copy = if let Some(shares) = &self.shares {
            let attributes = |node: &str| Some(&state.members.get(node)?.attributes);
            let point = self.pick.point(number, self.turn);
            shares.pick(&candidates, attributes, point)?
        } else if let Some(ranks) = ranks.filter(|_| !candidates.is_empty()) {
            let mut candidates = candidates;
            let turn = self.turn.wrapping_add(number as usize) % candidates.len();
            candidates.rotate_left(turn);
            let nodes: Vec<&str> = candidates.iter().map(|copy| copy.node).collect();
            candidates[ranks.best(&nodes)?]
        } else {
            self.pick.pick(&candidates, local, number, self.turn)?
        };
        Some((state.members.get(copy.node)?, copy.primary))
    }
}

/// How many live nodes hold shards.
fn holders(state: &ClusterState) -> usize {
    let members = state.members.values();
    members
        .filter(|member| member.is_data() && state.live.contains(&member.id))
        .count()
}

/// `pick` with the ids of the live nodes that the names, ids, patterns and attributes of `_only_nodes` select.
/// `manager` is the id of the cluster manager.
pub(crate) fn resolved(
    pick: &Pick,
    state: &ClusterState,
    local: &str,
    manager: Option<&str>,
) -> Pick {
    let Pick::OnlyNodes(asked) = pick else {
        return pick.clone();
    };
    if asked.is_empty() {
        return pick.clone();
    }
    let asked = asked.join(",");
    let nodes = state
        .live_members()
        .filter(|member| selects_member(member, manager == Some(&member.id), local, &asked));
    let mut nodes: Vec<String> = nodes.map(|member| member.id.clone()).collect();
    if nodes.is_empty() {
        // An empty list is `_only_local`.
        nodes.push(asked);
    }
    Pick::OnlyNodes(nodes)
}

/// Which copy of each shard of `index` this node searches: among the live primary, in-sync replicas and search copies,
/// as `pick` says (ADR 0024).
pub(crate) fn plan(
    cluster: &Cluster,
    engine: &Engine,
    index: &str,
    only: &Only,
    pick: &Pick,
) -> Result<Plan, IndexError> {
    plan_to(Some(Level::Read), cluster, engine, index, only, pick)
}

/// [`plan`] for a request that reads no documents, which no read block stops.
pub(crate) fn plan_unread(
    cluster: &Cluster,
    engine: &Engine,
    index: &str,
    only: &Only,
    pick: &Pick,
) -> Result<Plan, IndexError> {
    plan_to(None, cluster, engine, index, only, pick)
}

fn plan_to(
    level: Option<Level>,
    cluster: &Cluster,
    engine: &Engine,
    index: &str,
    only: &Only,
    pick: &Pick,
) -> Result<Plan, IndexError> {
    if !engine.is_recovered() {
        return Err(IndexError::recovering());
    }
    let shares = Shares::of(&cluster.weighted, &cluster.settings, pick)?;
    let mut names = match level {
        Some(level) => engine.catalog().resolve_for(index, level)?,
        None => engine.catalog().resolve(index)?,
    };
    names.sort();
    let state = cluster.state();
    let manager = cluster.manager().map(|member| member.id);
    let resolved = resolved(pick, &state, &cluster.local.id, manager.as_deref());
    let routes = only.routes(engine, index);
    let mut plan = Plan {
        by_node: BTreeMap::new(),
        failed: Vec::new(),
        metas: BTreeMap::new(),
        replicas: false,
        choice: Choice {
            pick: resolved,
            turn: Preference::turn(),
            ranks: cluster
                .settings
                .is_on(ADAPTIVE)
                .then(|| cluster.adaptive.ranks(holders(&state))),
            shares,
            strict: cluster.settings.is_on(STRICT_SEARCH),
            missing: BTreeSet::new(),
            refusals: BTreeMap::new(),
            until: None,
        },
    };
    for mut meta in names.iter().filter_map(|name| engine.catalog().get(name)) {
        meta.scripts = engine.shelf();
        for number in (0..meta.settings.number_of_shards)
            .filter(|n| only.keeps(&routes, &meta, *n))
            .take(if only.first { 1 } else { usize::MAX })
        {
            let shard = (meta.uuid.as_str(), number);
            match plan.choice.copy(&state, &cluster.local.id, shard) {
                Some((member, primary)) => {
                    plan.replicas |= !primary;
                    plan.by_node
                        .entry(member.id.clone())
                        .or_insert_with(|| (member.clone(), Vec::new()))
                        .1
                        .push((meta.uuid.clone(), number));
                }
                None if let Pick::OnlyNodes(asked) = pick
                    && !asked.is_empty() =>
                {
                    return Err(IndexError::illegal_argument(format!(
                        "no data nodes with criteria [{}] found for shard: [{}][{number}]",
                        asked.join(","),
                        meta.name
                    )));
                }
                None => plan.failed.push(FailedShard {
                    index: meta.name.clone(),
                    number,
                    refusal: None,
                }),
            }
        }
        plan.metas.insert(meta.name.clone(), meta);
    }
    // Only what reads documents counts as a search.
    if level.is_some() {
        shard_count::check(plan.shards())?;
    }
    Ok(plan)
}

impl Plan {
    /// How many shards the search reads or fails to.
    pub(crate) fn shards(&self) -> usize {
        let planned: usize = self.by_node.values().map(|(_, shards)| shards.len()).sum();
        planned + self.failed.len()
    }

    /// Whether `engine`, on node `local`, holds the primary of every shard the search reads.
    pub(super) fn is_held_by(&self, engine: &Engine, local: &str) -> bool {
        !self.replicas
            && self.failed.is_empty()
            && self.by_node.iter().all(|(node, (_, shards))| {
                node == local
                    && shards
                        .iter()
                        .all(|(uuid, number)| engine.is_local(uuid, *number))
            })
    }

    /// The nodes the search asks first.
    pub(crate) fn first(&self) -> Round {
        self.by_node.values().cloned().collect()
    }

    /// Asks each node for its shards, all nodes at once, and the next copy's node for the shards a node does not hold.
    /// A shard no copy of which is there joins `failed`.
    ///
    /// # Errors
    ///
    /// The first other error of a node.
    pub(crate) async fn ask<T, F: Future<Output = Result<T, Response>>>(
        &mut self,
        cluster: &Cluster,
        ask: impl Fn(Member, Shards) -> F,
    ) -> Result<Vec<T>, Response> {
        let mut round = self.first();
        let mut answers = Vec::new();
        while !round.is_empty() {
            let asks = round
                .iter()
                .map(|(member, shards)| ask(member.clone(), shards.clone()));
            let answered = futures_util::future::join_all(asks).await;
            let mut lost = Vec::new();
            for ((member, shards), answer) in round.into_iter().zip(answered) {
                match answer {
                    Ok(answer) => answers.push(answer),
                    Err(response) => lost.push(Lost::of(member.id, shards, response)?),
                }
            }
            round = self.next(cluster, lost).await;
        }
        Ok(answers)
    }

    /// The next copy of each shard of `lost`. Once every copy of a shard was asked, all are asked again until [`PATIENCE`]
    /// is over; the shard then joins `failed`. One that a busy node refused joins it at once: asking a busy node again
    /// makes it no less busy. Each shard is asked for on its own: a node refuses all the shards it is asked for when it
    /// lacks one.
    pub(crate) async fn next(&mut self, cluster: &Cluster, lost: Vec<Lost>) -> Round {
        let mut round = Round::new();
        if lost.is_empty() {
            return round;
        }
        let until = *self
            .choice
            .until
            .get_or_insert_with(|| Instant::now() + PATIENCE);
        let mut left = Vec::new();
        for Lost { node, shards, why } in lost {
            for (uuid, number) in shards {
                if let Elsewhere::Busy(reason) = &why {
                    let refusal = Refusal {
                        node: node.clone(),
                        reason: reason.clone(),
                    };
                    let shard = (uuid.clone(), number);
                    self.choice.refusals.insert(shard, refusal);
                }
                self.choice
                    .missing
                    .insert((node.clone(), uuid.clone(), number));
                left.push((uuid, number));
            }
        }
        loop {
            let state = cluster.state();
            left.retain(|(uuid, number)| {
                let copy = self.choice.copy(&state, &cluster.local.id, (uuid, *number));
                if let Some((member, _)) = copy {
                    round.push((member.clone(), vec![(uuid.clone(), *number)]));
                }
                copy.is_none()
            });
            let (refused, others) = left
                .into_iter()
                .partition(|shard| self.choice.refusals.contains_key(shard));
            left = others;
            self.fail(refused);
            if left.is_empty() || Instant::now() >= until {
                break;
            }
            tokio::time::sleep(PAUSE).await;
            self.choice
                .missing
                .retain(|(_, uuid, number)| !left.contains(&(uuid.clone(), *number)));
        }
        self.fail(left);
        round
    }

    fn fail(&mut self, shards: Shards) {
        for (uuid, number) in shards {
            let refusal = self.choice.refusals.remove(&(uuid.clone(), number));
            let name = self.metas.values().find(|meta| meta.uuid == uuid);
            self.failed.push(FailedShard {
                index: name.map_or(uuid, |meta| meta.name.clone()),
                number,
                refusal,
            });
        }
    }
}
