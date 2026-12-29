//! Copies that only search (ADR 0144), `index.number_of_search_replicas`: on nodes with the `search` role, which hold
//! no others. They read the shard's repository and hear nothing from its primary, so none ever takes over, and one
//! whose node is gone starts again on any other search node. An index that is search-only has no other copies.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{
    ClusterState, Copies, CopyOf, IndexShards, Member, ShardState, allocation::Rules, disk::Level,
    load::Load,
};

/// The version that applies this.
pub use edgewit_core::settings::search::SINCE;

/// What an index asks for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wanted {
    /// `index.number_of_search_replicas`.
    pub copies: u32,
    /// Whether it has no copies but these (`_scale`).
    pub only: bool,
}

impl Wanted {
    #[must_use]
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }
}

/// The search copies of one shard: their nodes, and those that hold a commit of the shard and answer searches.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchCopies {
    pub nodes: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub started: BTreeSet<String>,
}

impl SearchCopies {
    pub(super) fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Notes that the copy on `node` answers searches; `false` when there is none.
    fn start(&mut self, node: &String) -> bool {
        let held = self.nodes.contains(node);
        if held {
            self.started.insert(node.clone());
        }
        held
    }
}

impl Member {
    /// Whether it may hold copies that only search: those of the other roles never share its disk.
    #[must_use]
    pub fn is_search(&self) -> bool {
        self.roles == ["search"]
    }
}

impl ClusterState {
    /// Whether every member knows copies that only search.
    #[must_use]
    pub fn has_search_copies(&self) -> bool {
        self.all_have(SINCE)
    }

    /// The search copies of shard `shard` of index `uuid` that are allocated.
    #[must_use]
    pub fn search_copies(&self, uuid: &str, shard: u32) -> Vec<ShardState<'_>> {
        let Some(copies) = self.copies(uuid, shard) else {
            return Vec::new();
        };
        let members = copies.search.nodes.iter();
        members
            .filter_map(|node| self.members.get(node))
            .map(|member| {
                if copies.search.started.contains(&member.id) {
                    ShardState::Started(member)
                } else {
                    ShardState::Initializing(member)
                }
            })
            .collect()
    }

    /// The search copies allocated to node `id`, by index uuid and shard number.
    #[must_use]
    pub fn search_copies_of(&self, id: &str) -> BTreeSet<(String, u32)> {
        self.copies_where(|copies| copies.search.nodes.iter().any(|node| node == id))
    }

    /// Whether live search node `node` passes the allocation filters for a search copy of `index`.
    fn may_search(&self, node: &String, index: &IndexShards) -> bool {
        self.live.contains(node)
            && self.members.get(node).is_some_and(|member| {
                member.is_search()
                    && self.metadata.filters.allows(member)
                    && index.filters.allows(member)
            })
    }

    /// Notes that the search copy `copy` names holds a commit; `false` when there is none. Its term does not matter:
    /// any commit of the shard can be searched.
    pub(super) fn start_search(&mut self, copy: &CopyOf) -> bool {
        let copies = self
            .allocation
            .get_mut(&copy.uuid)
            .zip(usize::try_from(copy.shard).ok())
            .and_then(|(shards, number)| shards.get_mut(number));
        copies.is_some_and(|copies| copies.search.start(&copy.node))
    }
}

/// The decider that keeps a copy that only searches off `member`, and why, in OpenSearch's words.
pub(super) fn misfit(member: &Member) -> Option<(&'static str, String)> {
    (!member.is_search()).then(|| incompatible(member))
}

/// The refusal of search node `member` for an ordinary copy, and of another node for a search copy.
pub(super) fn incompatible(member: &Member) -> (&'static str, String) {
    let why = format!(
        "node and shard are not compatible. node: [{}], is search node: [{}]",
        member.id,
        member.is_search()
    );
    ("search_replica_allocation", why)
}

/// Leaves a shard of a search-only index without a primary and replicas. The next primary, in the next term, starts from
/// the repositories (ADR 0142), which hold everything the last one wrote.
pub(super) fn only_search(copies: &mut Copies) {
    *copies = Copies {
        term: copies.term,
        restored: Some(copies.term + 1),
        search: std::mem::take(&mut copies.search),
        ..Copies::default()
    };
}

/// Gives each shard in `allocation` the search copies its index wants, on live search nodes with room that pass the
/// filters, the one with the fewest copies first. A copy on a node that no longer passes stays until the others answer.
pub(super) fn allocate(
    state: &ClusterState,
    allocation: &mut BTreeMap<String, Vec<Copies>>,
    (load, rules): (&mut Load, &Rules),
) {
    if !state.has_search_copies() {
        return;
    }
    let holds = |node: &String| {
        state.live.contains(node) && state.members.get(node).is_some_and(Member::is_search)
    };
    for (uuid, index) in &state.metadata.indices {
        let wanted = usize::try_from(index.search.copies).unwrap_or(usize::MAX);
        for copies in allocation.get_mut(uuid).into_iter().flatten() {
            let search = &mut copies.search;
            search.nodes.retain(holds);
            let stays = |node: &String| state.may_search(node, index);
            let (mut nodes, leaving): (Vec<String>, Vec<String>) =
                search.nodes.drain(..).partition(stays);
            nodes.sort_by_key(|node| !search.started.contains(node));
            nodes.truncate(wanted);
            while nodes.len() < wanted {
                let target = load.target(uuid, (&Copies::default(), true), |node| {
                    state.may_search(node, index)
                        && !nodes.contains(node)
                        && rules.below(node, Level::Low)
                        && state.over_limit(load, uuid, node, true).is_none()
                });
                let Some(node) = target else {
                    break;
                };
                load.add(uuid, &node);
                nodes.push(node);
            }
            let ready = nodes.iter().filter(|node| search.started.contains(*node));
            let missing = wanted.saturating_sub(ready.count());
            nodes.extend(leaving.into_iter().take(missing));
            search.nodes = nodes;
            let nodes = &search.nodes;
            search.started.retain(|node| nodes.contains(node));
        }
    }
}

#[cfg(test)]
mod tests;
