//! `_cluster/reroute` commands (ADR 0060), as OpenSearch's allocation commands: move a started copy, cancel a copy,
//! allocate an unassigned replica, or force a primary onto a node, stale or empty, at the risk of losing data. They
//! run in order on the allocation; with `explain`, a command that may not run is reported and skipped instead of
//! failing them all.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    ClusterState, Copies, Member, Move,
    explain::{Ask, Decider, Deciders},
};

/// The version that applies reroute commands.
pub const SINCE: (u64, u64) = (3, 21);

/// One command, naming its index and nodes as the request does: a node by id or name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reroute {
    Move {
        index: String,
        shard: usize,
        from: String,
        to: String,
    },
    Cancel {
        index: String,
        shard: usize,
        node: String,
        allow_primary: bool,
    },
    AllocateReplica {
        index: String,
        shard: usize,
        node: String,
    },
    AllocateStalePrimary {
        index: String,
        shard: usize,
        node: String,
        accept_data_loss: bool,
    },
    AllocateEmptyPrimary {
        index: String,
        shard: usize,
        node: String,
        accept_data_loss: bool,
    },
}

impl Reroute {
    /// OpenSearch's name for the command.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Move { .. } => "move",
            Self::Cancel { .. } => "cancel",
            Self::AllocateReplica { .. } => "allocate_replica",
            Self::AllocateStalePrimary { .. } => "allocate_stale_primary",
            Self::AllocateEmptyPrimary { .. } => "allocate_empty_primary",
        }
    }

    fn target(&self) -> (&String, usize) {
        match self {
            Self::Move { index, shard, .. }
            | Self::Cancel { index, shard, .. }
            | Self::AllocateReplica { index, shard, .. }
            | Self::AllocateStalePrimary { index, shard, .. }
            | Self::AllocateEmptyPrimary { index, shard, .. } => (index, *shard),
        }
    }
}

/// Why the commands cannot run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// No index has this name.
    IndexNotFound(String),
    /// OpenSearch's `IllegalArgumentException`, with its reason.
    Illegal(String),
}

/// Runs `commands` in order on a copy of `state`'s allocation. Without `explain` the first that may not run refuses
/// them all; with it, such a command is skipped. Returns the new allocation and each command's decisions.
///
/// # Errors
///
/// A missing index, an unknown node, or (without `explain`) a command that may not run.
pub fn run(state: &ClusterState, commands: &[Reroute], explain: bool) -> Result<Rerouted, Refused> {
    let mut next = state.clone();
    let mut decisions = Vec::new();
    for command in commands {
        let (index, shard) = command.target();
        let uuid = next
            .metadata
            .indices
            .iter()
            .find(|(_, meta)| meta.name == *index)
            .map(|(uuid, _)| uuid.clone())
            .ok_or_else(|| Refused::IndexNotFound(index.clone()))?;
        let id = format!("[{index}][{shard}]");
        let outcome = one(&next, command, &uuid, shard, &id)?;
        match outcome {
            Ok((copies, decision)) => {
                if let Some(slot) = next
                    .allocation
                    .get_mut(&uuid)
                    .and_then(|shards| shards.get_mut(shard))
                {
                    *slot = copies;
                }
                decisions.push(decision);
            }
            Err((name, reason, _)) if explain => {
                decisions.push(vec![Decider {
                    name,
                    yes: false,
                    explanation: reason,
                }]);
            }
            Err((.., thrown)) => return Err(Refused::Illegal(thrown)),
        }
    }
    Ok((next.allocation, decisions))
}

/// Why a command may not run: the decider name and reason `explain` reports, and the error it fails with otherwise.
type Rejection = (&'static str, String, String);

/// A command that may run: the shard's new copies and the decisions that allowed it.
type Outcome = Result<(Copies, Vec<Decider>), Rejection>;

/// The allocation the commands leave, and each command's decisions.
type Rerouted = (BTreeMap<String, Vec<Copies>>, Vec<Vec<Decider>>);

/// Runs one command on `state`.
fn one(
    state: &ClusterState,
    command: &Reroute,
    uuid: &String,
    shard: usize,
    id: &str,
) -> Result<Outcome, Refused> {
    let resolve = |wanted: &String| {
        state
            .members
            .values()
            .find(|member| member.id == *wanted || member.name == *wanted)
            .ok_or_else(|| {
                Refused::Illegal(format!("failed to resolve [{wanted}], no matching nodes"))
            })
    };
    let mut copies = state
        .allocation
        .get(uuid)
        .and_then(|shards| shards.get(shard))
        .cloned()
        .ok_or_else(|| Refused::Illegal(format!("no such shard {id}")))?;
    let live = |node: &String| state.live.contains(node);
    let outcome = match command {
        Reroute::Move { from, to, .. } => {
            let (from, to) = (resolve(from)?, resolve(to)?);
            move_copy(state, &mut copies, from, to, (uuid, shard, id))?
                .map(|decided| (copies, decided))
        }
        Reroute::Cancel {
            node,
            allow_primary,
            ..
        } => {
            let member = resolve(node)?;
            cancel(&mut copies, member, *allow_primary, shard, id, live)
                .map(|decided| (copies, decided))
        }
        Reroute::AllocateReplica { node, .. } => {
            let member = resolve(node)?;
            allocate_replica(state, &mut copies, member, uuid, shard, id)
                .map(|decided| (copies, decided))
        }
        Reroute::AllocateStalePrimary {
            node,
            accept_data_loss,
            ..
        }
        | Reroute::AllocateEmptyPrimary {
            node,
            accept_data_loss,
            ..
        } => {
            let member = resolve(node)?;
            let keep = matches!(command, Reroute::AllocateStalePrimary { .. });
            primary(&mut copies, member, keep, *accept_data_loss, id, live)
                .map(|decided| (copies, decided))
        }
    };
    Ok(outcome)
}

/// Starts moving the started copy on `from` to `to`, when the deciders allow it there. `shard` is the index uuid, the
/// shard number and how OpenSearch names the shard.
fn move_copy(
    state: &ClusterState,
    copies: &mut Copies,
    from: &Member,
    to: &Member,
    (uuid, shard, id): (&String, usize, &str),
) -> Result<Result<Vec<Decider>, Rejection>, Refused> {
    const NAME: &str = "move_allocation_command";
    let (source, target) = (shown(from), shown(to));
    if let Some(member) = [from, to].into_iter().find(|member| !member.is_data()) {
        return Err(Refused::Illegal(format!(
            "[move_allocation] can't move {id} from {source} to {target}: source [{}] is not a data node.",
            member.name
        )));
    }
    let live = |node: &String| state.live.contains(node);
    if copies.primary.as_ref() != Some(&from.id) && !copies.replicas.contains(&from.id) {
        return Ok(Err((
            NAME,
            format!("shard {shard} not found"),
            format!("[move_allocation] can't move {id}, failed to find it on node {source}"),
        )));
    }
    if !started(copies, &from.id, live) {
        let leaving = copies
            .moving
            .as_ref()
            .is_some_and(|moving| moving.from == from.id);
        let shard_state = if leaving {
            "RELOCATING"
        } else {
            "INITIALIZING"
        };
        return Ok(Err((
            NAME,
            format!("shard {shard} has not been started"),
            format!(
                "[move_allocation] can't move {id}, shard is not started (state = {shard_state}]"
            ),
        )));
    }
    let decided =
        Deciders::manual(state).decide(uuid, shard, copies, &to.id, Ask::Move { from: &from.id });
    if let Some(reason) = refusal(&decided) {
        return Ok(Err((
            NAME,
            reason.clone(),
            format!(
                "[move_allocation] can't move {id}, from {source}, to {target}, since its not allowed, reason: \
                 {reason}"
            ),
        )));
    }
    copies.replicas.push(to.id.clone());
    copies.moving = Some(Move {
        from: from.id.clone(),
        to: to.id.clone(),
    });
    Ok(Ok(decided))
}

/// A node as OpenSearch's `DiscoveryNode` prints it, shortened to what Edgewit knows: `{name}{id}{address}`.
fn shown(member: &Member) -> String {
    format!(
        "{{{}}}{{{}}}{{{}}}",
        member.name, member.id, member.transport
    )
}

/// Whether the copy on `node` is started: on a live node, the primary or an in-sync replica, and not moving.
fn started(copies: &Copies, node: &String, live: impl Fn(&String) -> bool) -> bool {
    live(node)
        && (copies.primary.as_ref() == Some(node) || copies.in_sync.contains(node))
        && copies
            .moving
            .as_ref()
            .is_none_or(|moving| moving.from != *node && moving.to != *node)
}

/// The deciders that say no, as OpenSearch prints a decision: `[NO(reason), …]`; none when all say yes.
fn refusal(decided: &[Decider]) -> Option<String> {
    let refused: Vec<String> = decided
        .iter()
        .filter(|decider| !decider.yes)
        .map(|decider| format!("NO({})", decider.explanation))
        .collect();
    (!refused.is_empty()).then(|| format!("[{}]", refused.join(", ")))
}

fn cancel(
    copies: &mut Copies,
    member: &Member,
    allow_primary: bool,
    shard: usize,
    id: &str,
    live: impl Fn(&String) -> bool,
) -> Result<Vec<Decider>, Rejection> {
    const NAME: &str = "cancel_allocation_command";
    let node = &member.id;
    let target = shown(member);
    let is_primary = copies.primary.as_ref() == Some(node);
    if !is_primary && !copies.replicas.contains(node) {
        let reason = format!("can't cancel {id}, failed to find it on node {target}");
        return Err((
            NAME,
            reason.clone(),
            format!("[cancel_allocation] {reason}"),
        ));
    }
    if is_primary && !allow_primary {
        let shard_state = if started(copies, node, &live) {
            "started"
        } else {
            "relocating"
        };
        let reason =
            format!("can't cancel {id} on node {target}, shard is primary and {shard_state}");
        return Err((
            NAME,
            reason.clone(),
            format!("[cancel_allocation] {reason}"),
        ));
    }
    match copies.moving.clone() {
        // Cancelling either end of a move cancels the move; the copy it was leaving stays.
        Some(moving) if moving.to == *node || moving.from == *node => {
            copies.replicas.retain(|replica| *replica != moving.to);
            copies.in_sync.remove(&moving.to);
            copies.moving = None;
        }
        _ if is_primary => {
            // An in-sync replica takes over; without one the primary starts again where it is, as OpenSearch
            // reinitializes it from its store.
            if let Some(next) = copies.in_sync.iter().find(|replica| live(replica)).cloned() {
                copies.replicas.retain(|replica| *replica != next);
                // The other replicas are brought in line with the new primary, as on a failover.
                copies.in_sync.clear();
                copies.primary = Some(next);
                copies.term += 1;
            }
        }
        _ => {
            copies.replicas.retain(|replica| replica != node);
            copies.in_sync.remove(node);
        }
    }
    Ok(vec![Decider {
        name: NAME,
        yes: true,
        explanation: format!("shard {shard} on node {target} can be cancelled"),
    }])
}

fn allocate_replica(
    state: &ClusterState,
    copies: &mut Copies,
    member: &Member,
    uuid: &String,
    shard: usize,
    id: &str,
) -> Result<Vec<Decider>, Rejection> {
    const NAME: &str = "allocate_replica (allocation command)";
    let rejected =
        |reason: String| Err((NAME, reason.clone(), format!("[allocate_replica] {reason}")));
    if !member.is_data() {
        return rejected(format!(
            "allocation can only be done on data nodes, not [{}]",
            member.name
        ));
    }
    if copies
        .primary
        .as_ref()
        .is_none_or(|node| !state.live.contains(node))
    {
        return rejected(format!(
            "trying to allocate a replica shard {id}, while corresponding primary shard is still unassigned"
        ));
    }
    let wanted = state.metadata.indices.get(uuid).map_or(0, |index| {
        usize::try_from(index.replicas).unwrap_or(usize::MAX)
    });
    let waiting = copies
        .replicas
        .iter()
        .position(|node| !state.live.contains(node));
    if waiting.is_none() && copies.replicas.len() >= wanted {
        return rejected(format!(
            "all copies of {id} are already assigned. Use the move allocation command instead"
        ));
    }
    let decided = Deciders::manual(state).decide(
        uuid,
        shard,
        copies,
        &member.id,
        Ask::Allocate { primary: false },
    );
    if let Some(reason) = refusal(&decided) {
        return Err((
            NAME,
            reason.clone(),
            format!(
                "[allocate_replica] allocation of {id} on node {} is not allowed, reason: {reason}",
                shown(member)
            ),
        ));
    }
    match waiting {
        Some(position) => copies.replicas[position].clone_from(&member.id),
        None => copies.replicas.push(member.id.clone()),
    }
    Ok(decided)
}

fn primary(
    copies: &mut Copies,
    member: &Member,
    stale: bool,
    accept_data_loss: bool,
    id: &str,
    live: impl Fn(&String) -> bool,
) -> Result<Vec<Decider>, Rejection> {
    let (name, command) = if stale {
        (
            "allocate_stale_primary (allocation command)",
            "allocate_stale_primary",
        )
    } else {
        (
            "allocate_empty_primary (allocation command)",
            "allocate_empty_primary",
        )
    };
    let rejected = |reason: String| Err((name, reason.clone(), format!("[{command}] {reason}")));
    let node = &member.id;
    if !member.is_data() || !live(node) {
        return rejected(format!(
            "allocation can only be done on data nodes, not [{}]",
            member.name
        ));
    }
    if copies.primary.as_ref().is_some_and(&live) {
        return rejected(format!("primary {id} is already assigned"));
    }
    if !accept_data_loss {
        // OpenSearch words the stale command's warning as the empty one's.
        return rejected(format!(
            "allocating an empty primary for {id} can result in data loss. Please confirm by setting the \
             accept_data_loss parameter to true"
        ));
    }
    let holds = copies.replicas.contains(node);
    if stale && !holds {
        return rejected(format!(
            "trying to allocate an existing primary shard {id}, while no such shard has ever been active"
        ));
    }
    if !stale && holds {
        return rejected(format!(
            "node [{}] holds a copy of {id}: allocate a stale primary to keep its data",
            member.name
        ));
    }
    // The other copies are copied again from the new primary, which has none of their writes.
    copies.primary = Some(node.clone());
    copies.term += 1;
    copies.replicas.clear();
    copies.in_sync.clear();
    copies.moving = None;
    Ok(vec![Decider {
        name,
        yes: true,
        explanation: "ignore deciders".to_owned(),
    }])
}

#[cfg(test)]
mod tests;
