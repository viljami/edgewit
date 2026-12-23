use std::collections::{BTreeMap, BTreeSet};

use super::{Refused, Reroute, run};
use crate::state::{
    ClusterState, Command, Copies, IndexShards, Member, Metadata, search::SearchCopies,
};

fn member(id: &str) -> Member {
    Member {
        id: id.to_owned(),
        name: format!("node-{id}"),
        transport: format!("{id}:9300"),
        roles: vec!["data".to_owned()],
        version: "3.21.0".to_owned(),
        ..Member::default()
    }
}

/// Nodes `a`, `b` and `c`; index `logs` (`u1`) of one shard and one replica, its primary on `a` and the replica in
/// sync on `b`.
fn state() -> ClusterState {
    let mut state = ClusterState::default();
    for (version, id) in (1..).zip(["a", "b", "c"]) {
        state.apply(&Command::Join(member(id)), version);
    }
    state.metadata = Metadata {
        indices: BTreeMap::from([(
            "u1".to_owned(),
            IndexShards {
                name: "logs".to_owned(),
                shards: 1,
                replicas: 1,
                ..IndexShards::default()
            },
        )]),
        ..Metadata::default()
    };
    state.allocation = BTreeMap::from([(
        "u1".to_owned(),
        vec![Copies {
            primary: Some("a".to_owned()),
            term: 1,
            replicas: vec!["b".to_owned()],
            in_sync: BTreeSet::from(["b".to_owned()]),
            moving: None,
            restored: None,
            search: SearchCopies::default(),
        }],
    )]);
    state
}

fn move_to(to: &str) -> Reroute {
    Reroute::Move {
        index: "logs".to_owned(),
        shard: 0,
        from: "a".to_owned(),
        to: to.to_owned(),
    }
}

fn refused(commands: &[Reroute]) -> String {
    match run(&state(), commands, false) {
        Err(Refused::Illegal(reason)) => reason,
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn a_move_starts_copying_to_the_new_node() {
    let (allocation, decisions) = run(&state(), &[move_to("node-c")], false).unwrap();
    let copies = &allocation["u1"][0];
    assert_eq!(copies.replicas, ["b", "c"]);
    let moving = copies.moving.as_ref().unwrap();
    assert_eq!((moving.from.as_str(), moving.to.as_str()), ("a", "c"));
    assert!(decisions[0].iter().all(|decider| decider.yes));
}

#[test]
fn a_move_to_a_node_holding_a_copy_is_refused_with_the_deciders_reason() {
    assert_eq!(
        refused(&[move_to("b")]),
        "[move_allocation] can't move [logs][0], from {node-a}{a}{a:9300}, to {node-b}{b}{b:9300}, since its not \
         allowed, reason: [NO(a copy of this shard is already allocated to this node [[logs][0], node[b], [R], \
         s[STARTED]])]"
    );
}

#[test]
fn with_explain_a_refused_command_is_skipped_and_the_others_run() {
    let commands = [move_to("b"), move_to("c")];
    let (allocation, decisions) = run(&state(), &commands, true).unwrap();
    assert!(!decisions[0][0].yes);
    assert_eq!(decisions[0][0].name, "move_allocation_command");
    assert!(allocation["u1"][0].moving.is_some());
}

#[test]
fn a_primary_is_cancelled_only_when_allowed() {
    let cancel = |allow_primary| Reroute::Cancel {
        index: "logs".to_owned(),
        shard: 0,
        node: "a".to_owned(),
        allow_primary,
    };
    assert_eq!(
        refused(&[cancel(false)]),
        "[cancel_allocation] can't cancel [logs][0] on node {node-a}{a}{a:9300}, shard is primary and started"
    );
    let (allocation, _) = run(&state(), &[cancel(true)], false).unwrap();
    let copies = &allocation["u1"][0];
    assert_eq!(
        copies.primary.as_deref(),
        Some("b"),
        "the in-sync replica takes over"
    );
    assert_eq!(copies.term, 2);
}

#[test]
fn a_cancelled_replica_is_dropped() {
    let cancel = Reroute::Cancel {
        index: "logs".to_owned(),
        shard: 0,
        node: "b".to_owned(),
        allow_primary: false,
    };
    let (allocation, _) = run(&state(), &[cancel], false).unwrap();
    assert!(allocation["u1"][0].replicas.is_empty());
}

#[test]
fn an_assigned_replica_cannot_be_allocated_again() {
    let command = Reroute::AllocateReplica {
        index: "logs".to_owned(),
        shard: 0,
        node: "c".to_owned(),
    };
    assert_eq!(
        refused(&[command]),
        "[allocate_replica] all copies of [logs][0] are already assigned. Use the move allocation command instead"
    );
}

#[test]
fn an_empty_primary_replaces_one_whose_node_is_gone_once_data_loss_is_accepted() {
    let mut state = state();
    state.live.remove("a");
    let empty = |accept_data_loss| Reroute::AllocateEmptyPrimary {
        index: "logs".to_owned(),
        shard: 0,
        node: "c".to_owned(),
        accept_data_loss,
    };
    let Err(Refused::Illegal(reason)) = run(&state, &[empty(false)], false) else {
        panic!("not refused");
    };
    assert_eq!(
        reason,
        "[allocate_empty_primary] allocating an empty primary for [logs][0] can result in data loss. Please confirm \
         by setting the accept_data_loss parameter to true"
    );
    let (allocation, _) = run(&state, &[empty(true)], false).unwrap();
    let copies = &allocation["u1"][0];
    assert_eq!(copies.primary.as_deref(), Some("c"));
    assert_eq!(copies.term, 2);
    assert!(
        copies.replicas.is_empty(),
        "the old replica is copied again"
    );
}

#[test]
fn a_missing_index_or_node_refuses_the_commands() {
    let missing_index = Reroute::AllocateReplica {
        index: "nope".to_owned(),
        shard: 0,
        node: "c".to_owned(),
    };
    assert_eq!(
        run(&state(), &[missing_index], true),
        Err(Refused::IndexNotFound("nope".to_owned()))
    );
    assert_eq!(
        refused(&[move_to("z")]),
        "failed to resolve [z], no matching nodes"
    );
}

#[test]
fn the_state_applies_reroute_commands() {
    let mut state = state();
    state.apply(&Command::Reroute(vec![move_to("c")]), 10);
    assert!(state.allocation["u1"][0].moving.is_some());
}
