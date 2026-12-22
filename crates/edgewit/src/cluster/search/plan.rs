//! Which node searches each shard: the copy a search reads it from.

use std::collections::BTreeMap;

use edgewit_cluster::Member;
use edgewit_core::{catalog::IndexMeta, engine::Engine, error::IndexError};

use crate::{
    cluster::Cluster,
    preference::{Candidate, Only, Pick, Preference},
};

/// The shards of a search, by the node of the copy each is read from, and the ones without a copy to read.
pub(crate) struct Plan {
    pub(crate) by_node: BTreeMap<String, (Member, Vec<(String, u32)>)>,
    pub(crate) failed: Vec<(String, u32)>,
    pub(crate) metas: BTreeMap<String, IndexMeta>,
    /// Whether some shard is read from a replica.
    pub(super) replicas: bool,
}

/// Which copy of each shard of `index` this node searches: among the live primary and in-sync replicas, as `pick`
/// says (ADR 0024).
pub(crate) fn plan(
    cluster: &Cluster,
    engine: &Engine,
    index: &str,
    only: &Only,
    pick: &Pick,
) -> Result<Plan, IndexError> {
    if !engine.is_recovered() {
        return Err(IndexError::recovering());
    }
    let mut names = engine.catalog().resolve(index)?;
    names.sort();
    let state = cluster.state();
    let turn = Preference::turn();
    let mut plan = Plan {
        by_node: BTreeMap::new(),
        failed: Vec::new(),
        metas: BTreeMap::new(),
        replicas: false,
    };
    for meta in names.iter().filter_map(|name| engine.catalog().get(name)) {
        for number in (0..meta.settings.number_of_shards)
            .filter(|n| only.keeps(meta.settings.number_of_shards, *n))
        {
            let candidates: Vec<Candidate<'_>> = state
                .copies(&meta.uuid, number)
                .map(|copies| {
                    let primary = copies.primary.iter().map(|node| Candidate {
                        node,
                        primary: true,
                    });
                    let replicas = copies
                        .replicas
                        .iter()
                        .filter(|node| copies.in_sync.contains(*node))
                        .map(|node| Candidate {
                            node,
                            primary: false,
                        });
                    primary
                        .chain(replicas)
                        .filter(|copy| state.live.contains(copy.node))
                        .collect()
                })
                .unwrap_or_default();
            let member = pick
                .pick(&candidates, &cluster.local.id, number, turn)
                .and_then(|copy| Some((state.members.get(copy.node)?, copy.primary)));
            match member {
                Some((member, primary)) => {
                    plan.replicas |= !primary;
                    plan.by_node
                        .entry(member.id.clone())
                        .or_insert_with(|| (member.clone(), Vec::new()))
                        .1
                        .push((meta.uuid.clone(), number));
                }
                None => plan.failed.push((meta.name.clone(), number)),
            }
        }
        plan.metas.insert(meta.name.clone(), meta);
    }
    Ok(plan)
}
