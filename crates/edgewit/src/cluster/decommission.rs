//! What the cluster manager does while a zone is taken out of service or brought back (ADR 0212): the zone's nodes stop
//! voting, drain, and are then left out of the live nodes (`discovery`). Each step is found from the state alone, so the
//! next manager carries on where one stopped.

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use edgewit_cluster::{ClusterState, Member, openraft::ChangeMembers};

use super::{discovery::now_ms, quorum, route::Context, sync};
use crate::decommission::Decommission;

/// How often the manager looks for the next step.
const TICK: Duration = Duration::from_millis(500);

/// The live nodes that vote or stop voting, by Raft id.
#[derive(Debug, Default, PartialEq, Eq)]
struct Voters {
    add: BTreeSet<u64>,
    remove: BTreeSet<u64>,
}

impl Voters {
    /// What changes for `voting` to be the live nodes that are eligible, neither excluded nor in the zone to go.
    fn of(state: &ClusterState, voting: &BTreeSet<u64>, going: Option<&Decommission>) -> Self {
        let mut voters = Self::default();
        for member in state.members.values().filter(|member| member.is_manager()) {
            let goes = going.is_some_and(|going| going.covers(&member.attributes));
            let voting = voting.contains(&member.raft_id);
            let kept = !goes && !state.voting_exclusions.contains(&member.id);
            if goes && voting {
                voters.remove.insert(member.raft_id);
            } else if kept && !voting && state.live.contains(&member.id) {
                voters.add.insert(member.raft_id);
            }
        }
        voters
    }
}

/// The voter, by Raft id, to hand the cluster to when `local` is in the zone to go.
fn next_manager(
    state: &ClusterState,
    local: &Member,
    voting: &BTreeSet<u64>,
    going: Option<&Decommission>,
) -> Option<u64> {
    let going = going.filter(|going| going.covers(&local.attributes))?;
    let mut left = state
        .live_members()
        .filter(|member| voting.contains(&member.raft_id) && !going.covers(&member.attributes));
    left.next().map(|member| member.raft_id)
}

/// Takes the next step whenever this node is the manager, until the process ends.
pub async fn run(context: Arc<Context>) {
    loop {
        tokio::time::sleep(TICK).await;
        if context.cluster.is_leader()
            && let Err(err) = step(&context).await
        {
            tracing::debug!("taking a zone out of service: {err}");
        }
    }
}

async fn step(context: &Context) -> Result<(), String> {
    let cluster = &context.cluster;
    let going = context.node.decommission.get();
    let voting = quorum::voting(cluster);
    let state = cluster.state();
    let voters = Voters::of(&state, &voting, going.as_ref());
    if !voters.add.is_empty() {
        // Whether the others can stop voting is seen at the next look, with these among the voters.
        let change = ChangeMembers::AddVoterIds(voters.add);
        let changed = cluster.raft.change_membership(change, true).await;
        return changed.map(|_| ()).map_err(|err| err.to_string());
    }
    if !voters.remove.is_empty() && !quorum::stays(&state, &voting, &voters.remove) {
        return Err(quorum::TOO_FEW.to_owned());
    }
    if let Some(next) = next_manager(&state, &cluster.local, &voting, going.as_ref()) {
        tracing::info!("handing the cluster over: this node goes out of service");
        let handed = cluster.raft.trigger().transfer_leader(next).await;
        return handed.map_err(|err| err.to_string());
    }
    if !voters.remove.is_empty() {
        let change = ChangeMembers::RemoveVoters(voters.remove);
        let changed = cluster.raft.change_membership(change, true).await;
        changed.map_err(|err| err.to_string())?;
    }
    let _metadata = cluster.lock_metadata().await;
    let Some(going) = context.node.decommission.get() else {
        return Ok(());
    };
    if let Some(next) = going.next(now_ms()) {
        tracing::info!("{next} is {}", next.status);
        let kept = context.node.decommission.set(Some(next));
        kept.map_err(|err| err.to_string())?;
        sync::publish(cluster, &context.engine, &context.node).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
