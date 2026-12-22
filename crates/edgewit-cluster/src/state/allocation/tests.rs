use std::collections::{BTreeMap, BTreeSet};

use super::super::{
    ClusterState, Command, Copies, CopyOf, IndexShards, Member, Metadata, Move, ShardState,
};

fn member(id: &str) -> Member {
    Member {
        id: id.to_owned(),
        name: format!("node-{id}"),
        raft_id: crate::raft_id(id),
        roles: vec!["cluster_manager".to_owned(), "data".to_owned()],
        ..Member::default()
    }
}

/// Nodes `ids` joined, then index `u1` with `shards` shards and `replicas` replicas.
fn cluster(ids: &[&str], shards: u32, replicas: u32) -> ClusterState {
    let mut state = ClusterState::default();
    for (version, id) in (1..).zip(ids) {
        state.apply(&Command::Join(member(id)), version);
    }
    let index = IndexShards {
        name: "logs".to_owned(),
        shards,
        replicas,
        delayed_ms: 0,
        ..IndexShards::default()
    };
    state.apply(
        &Command::Metadata(Metadata {
            files: BTreeMap::new(),
            disk: crate::state::disk::Thresholds::default(),
            filters: crate::state::filter::Filters::default(),
            awareness: crate::state::awareness::Awareness::default(),
            indices: BTreeMap::from([("u1".to_owned(), index)]),
        }),
        10,
    );
    state
}

fn in_sync(state: &mut ClusterState, shard: u32, node: &str, version: u64) {
    let term = state.allocation["u1"][shard as usize].term;
    state.apply(
        &Command::InSync(CopyOf {
            uuid: "u1".to_owned(),
            shard,
            node: node.to_owned(),
            term,
        }),
        version,
    );
}

fn live(state: &mut ClusterState, ids: &[&str], version: u64) {
    state.apply(
        &Command::Live(ids.iter().map(|id| (*id).to_owned()).collect()),
        version,
    );
}

#[test]
fn each_copy_of_a_shard_is_on_its_own_node() {
    let state = cluster(&["a", "b", "c"], 3, 2);
    for copies in &state.allocation["u1"] {
        let mut nodes: Vec<&String> = copies.primary.iter().chain(&copies.replicas).collect();
        assert_eq!(nodes.len(), 3);
        nodes.sort();
        nodes.dedup();
        assert_eq!(nodes.len(), 3, "{copies:?}");
        assert_eq!(copies.term, 1);
        assert!(copies.in_sync.is_empty());
    }
}

#[test]
fn replicas_beyond_the_data_nodes_wait_unassigned() {
    let state = cluster(&["a", "b"], 1, 2);
    let copies = &state.allocation["u1"][0];
    assert_eq!(copies.replicas.len(), 1);
    assert_eq!(state.replicas("u1", 0).len(), 1);
}

#[test]
fn a_new_replica_initializes_until_it_is_in_sync() {
    let mut state = cluster(&["a", "b"], 1, 1);
    assert!(matches!(
        state.replicas("u1", 0).as_slice(),
        [ShardState::Initializing(member)] if member.id == "b"
    ));
    in_sync(&mut state, 0, "b", 11);
    assert!(matches!(
        state.replicas("u1", 0).as_slice(),
        [ShardState::Started(member)] if member.id == "b"
    ));
}

#[test]
fn an_in_sync_replica_takes_over_from_a_gone_primary() {
    let mut state = cluster(&["a", "b", "c"], 1, 1);
    let primary = state.allocation["u1"][0].primary.clone().unwrap();
    let replica = state.allocation["u1"][0].replicas[0].clone();
    in_sync(&mut state, 0, &replica, 11);
    let others: Vec<&str> = ["a", "b", "c"]
        .into_iter()
        .filter(|id| *id != primary)
        .collect();
    live(&mut state, &others, 12);
    let copies = &state.allocation["u1"][0];
    assert_eq!(copies.primary.as_ref(), Some(&replica));
    assert_eq!(copies.term, 2);
    // The third node gets the missing replica.
    assert_eq!(copies.replicas.len(), 1);
    assert_ne!(copies.replicas[0], primary);
    assert_ne!(copies.replicas[0], replica);
}

#[test]
fn the_other_replicas_are_brought_in_line_with_a_new_primary() {
    let mut state = cluster(&["a", "b", "c"], 1, 2);
    let primary = state.allocation["u1"][0].primary.clone().unwrap();
    let replicas = state.allocation["u1"][0].replicas.clone();
    in_sync(&mut state, 0, &replicas[0], 11);
    in_sync(&mut state, 0, &replicas[1], 12);
    let others = ["a", "b", "c"].into_iter().filter(|id| *id != primary);
    live(&mut state, &others.collect::<Vec<_>>(), 13);
    let copies = &state.allocation["u1"][0];
    let promoted = copies.primary.clone().unwrap();
    assert!(replicas.contains(&promoted));
    assert_eq!(copies.term, 2);
    // It may have missed the old primary's last writes, which the new primary's own reuse their `_seq_no`s.
    assert!(copies.in_sync.is_empty(), "{copies:?}");
    assert!(!copies.replicas.contains(&promoted), "{copies:?}");
}

#[test]
fn a_replica_not_in_sync_does_not_take_over() {
    let mut state = cluster(&["a", "b"], 1, 1);
    let primary = state.allocation["u1"][0].primary.clone().unwrap();
    let other = if primary == "a" { "b" } else { "a" };
    live(&mut state, &[other], 11);
    let copies = &state.allocation["u1"][0];
    assert_eq!(copies.primary.as_ref(), Some(&primary));
    assert_eq!(copies.term, 1);
    assert_eq!(state.shard("u1", 0), ShardState::Unassigned);
}

#[test]
fn a_stale_replica_leaves_the_in_sync_set() {
    let mut state = cluster(&["a", "b"], 1, 1);
    in_sync(&mut state, 0, "b", 11);
    state.apply(
        &Command::Stale(CopyOf {
            uuid: "u1".to_owned(),
            shard: 0,
            node: "b".to_owned(),
            term: 1,
        }),
        12,
    );
    assert!(state.allocation["u1"][0].in_sync.is_empty());
}

#[test]
fn a_claim_from_an_older_term_changes_nothing() {
    let mut state = cluster(&["a", "b"], 1, 1);
    state.apply(
        &Command::InSync(CopyOf {
            uuid: "u1".to_owned(),
            shard: 0,
            node: "b".to_owned(),
            term: 0,
        }),
        11,
    );
    assert!(state.allocation["u1"][0].in_sync.is_empty());
}

#[test]
fn fewer_replicas_drop_the_newest_ones() {
    let mut state = cluster(&["a", "b", "c"], 1, 2);
    let first = state.allocation["u1"][0].replicas[0].clone();
    let index = IndexShards {
        name: "logs".to_owned(),
        shards: 1,
        replicas: 1,
        delayed_ms: 0,
        ..IndexShards::default()
    };
    state.apply(
        &Command::Metadata(Metadata {
            files: BTreeMap::new(),
            disk: crate::state::disk::Thresholds::default(),
            filters: crate::state::filter::Filters::default(),
            awareness: crate::state::awareness::Awareness::default(),
            indices: BTreeMap::from([("u1".to_owned(), index)]),
        }),
        11,
    );
    assert_eq!(state.allocation["u1"][0].replicas, [first]);
}

#[test]
fn a_removed_node_without_a_replica_leaves_its_shard_to_start_again_elsewhere() {
    let mut state = cluster(&["a", "b"], 2, 0);
    let on_b: Vec<u32> = state.shards_of("b").into_iter().map(|(_, n)| n).collect();
    state.apply(&Command::Remove("b".to_owned()), 11);
    for shard in on_b {
        let copies = &state.allocation["u1"][shard as usize];
        assert_eq!(copies.primary.as_deref(), Some("a"));
        assert_eq!(copies.term, 2);
    }
    assert_eq!(
        state.shards_of("a"),
        BTreeSet::from([("u1".to_owned(), 0), ("u1".to_owned(), 1)])
    );
}

/// Every copy of every shard of `u1` reported in sync, from `version` on.
fn all_in_sync(state: &mut ClusterState, version: u64) -> u64 {
    let mut version = version;
    for shard in 0..u32::try_from(state.allocation["u1"].len()).unwrap() {
        for node in state.allocation["u1"][shard as usize].replicas.clone() {
            in_sync(state, shard, &node, version);
            version += 1;
        }
    }
    version
}

fn held_by(state: &ClusterState, node: &str) -> usize {
    state.allocation["u1"]
        .iter()
        .filter(|copies| {
            copies.primary.as_deref() == Some(node) || copies.replicas.iter().any(|n| n == node)
        })
        .count()
}

#[test]
fn a_node_that_joins_later_gets_a_copy_moved_to_it_a_replica_first() {
    let mut state = cluster(&["a", "b"], 2, 1);
    let version = all_in_sync(&mut state, 11);
    state.apply(&Command::Join(member("c")), version);
    let moving: Vec<&Copies> = state.allocation["u1"]
        .iter()
        .filter(|copies| copies.moving.is_some())
        .collect();
    assert_eq!(moving.len(), 1);
    let copies = moving[0].clone();
    assert_eq!(
        copies.moving,
        Some(Move {
            from: "b".to_owned(),
            to: "c".to_owned()
        })
    );
    // a holds both primaries, b both replicas: b's replica moves rather than a primary.
    assert_eq!(copies.primary.as_deref(), Some("a"));
    let shard = state.allocation["u1"]
        .iter()
        .position(|c| c.moving.is_some())
        .unwrap();
    in_sync(&mut state, u32::try_from(shard).unwrap(), "c", version + 1);
    let copies = &state.allocation["u1"][shard];
    assert_eq!(copies.moving, None);
    assert_eq!(copies.replicas, ["c"]);
    assert!(copies.in_sync.contains("c"));
    assert_eq!(copies.term, 1);
    assert_eq!(
        [
            held_by(&state, "a"),
            held_by(&state, "b"),
            held_by(&state, "c")
        ],
        [2, 1, 1]
    );
    assert!(state.allocation["u1"].iter().all(|c| c.moving.is_none()));
}

#[test]
fn a_primary_moves_when_its_node_holds_no_replica_to_move() {
    let mut state = cluster(&["a"], 2, 0);
    state.apply(&Command::Join(member("b")), 11);
    let copies = &state.allocation["u1"][0];
    assert_eq!(copies.replicas, ["b"]);
    assert_eq!(
        copies.moving,
        Some(Move {
            from: "a".to_owned(),
            to: "b".to_owned()
        })
    );
    in_sync(&mut state, 0, "b", 12);
    let copies = &state.allocation["u1"][0];
    assert_eq!(copies.primary.as_deref(), Some("b"));
    assert_eq!(copies.term, 2);
    assert!(copies.replicas.is_empty());
    assert_eq!(copies.moving, None);
    assert_eq!(state.allocation["u1"][1].primary.as_deref(), Some("a"));
}

#[test]
fn a_handed_over_primary_has_its_other_replicas_copied_again() {
    let mut copies = Copies {
        primary: Some("a".to_owned()),
        term: 3,
        replicas: vec!["b".to_owned(), "d".to_owned()],
        in_sync: BTreeSet::from(["b".to_owned(), "d".to_owned()]),
        moving: Some(Move {
            from: "a".to_owned(),
            to: "d".to_owned(),
        }),
    };
    super::settle(&mut copies);
    assert_eq!(copies.primary.as_deref(), Some("d"));
    assert_eq!(copies.term, 4);
    assert_eq!(copies.replicas, ["b"]);
    assert!(copies.in_sync.is_empty());
}

#[test]
fn a_move_ends_when_its_target_leaves() {
    let mut state = cluster(&["a"], 2, 0);
    state.apply(&Command::Join(member("b")), 11);
    live(&mut state, &["a"], 12);
    let copies = &state.allocation["u1"][0];
    assert_eq!(copies.moving, None);
    assert!(copies.replicas.is_empty());
    assert_eq!(copies.primary.as_deref(), Some("a"));
}

#[test]
fn nothing_moves_while_a_copy_is_not_in_sync() {
    let mut state = cluster(&["a", "b"], 2, 1);
    state.apply(&Command::Join(member("c")), 11);
    assert!(state.allocation["u1"].iter().all(|c| c.moving.is_none()));
    assert_eq!(held_by(&state, "c"), 0);
}

#[test]
fn nodes_within_one_copy_of_each_other_stay_as_they_are() {
    let mut state = cluster(&["a", "b"], 3, 0);
    state.apply(&Command::Join(member("c")), 11);
    // 3 shards: a and b hold two and one; c gets one moved, then all hold one.
    let shard = state.allocation["u1"]
        .iter()
        .position(|c| c.moving.is_some())
        .unwrap();
    in_sync(&mut state, u32::try_from(shard).unwrap(), "c", 12);
    assert_eq!(
        [
            held_by(&state, "a"),
            held_by(&state, "b"),
            held_by(&state, "c")
        ],
        [1, 1, 1]
    );
    assert!(state.allocation["u1"].iter().all(|c| c.moving.is_none()));
}

/// [`cluster`] whose index waits `delay_ms` for a node that left, every copy in sync, the clock at 1000.
fn waiting_cluster(ids: &[&str], replicas: u32, delay_ms: u64) -> ClusterState {
    let mut state = cluster(ids, 1, replicas);
    let mut index = state.metadata.indices["u1"].clone();
    index.delayed_ms = delay_ms;
    state.apply(
        &Command::Metadata(Metadata {
            files: BTreeMap::new(),
            disk: crate::state::disk::Thresholds::default(),
            filters: crate::state::filter::Filters::default(),
            awareness: crate::state::awareness::Awareness::default(),
            indices: BTreeMap::from([("u1".to_owned(), index)]),
        }),
        11,
    );
    let version = all_in_sync(&mut state, 12);
    state.apply(&Command::Tick(1000), version);
    state
}

fn live_at(state: &mut ClusterState, ids: &[&str], at: u64, version: u64) {
    state.apply(
        &Command::LiveAt {
            live: ids.iter().map(|id| (*id).to_owned()).collect(),
            at,
        },
        version,
    );
}

#[test]
fn a_replica_waits_unassigned_for_its_node_within_the_delay() {
    let mut state = waiting_cluster(&["a", "b", "c"], 1, 60_000);
    let replica = state.allocation["u1"][0].replicas[0].clone();
    let others: Vec<&str> = ["a", "b", "c"]
        .into_iter()
        .filter(|id| *id != replica)
        .collect();
    live_at(&mut state, &others, 2000, 50);

    let copies = &state.allocation["u1"][0];
    assert_eq!(copies.replicas, vec![replica.clone()], "{copies:?}");
    assert!(copies.in_sync.is_empty(), "{copies:?}");
    assert_eq!(state.replicas("u1", 0), vec![ShardState::Unassigned]);
    assert!(state.waits_for("u1", &replica));
    assert_eq!(state.next_expiry(), Some(62_000));
}

#[test]
fn a_returning_node_gets_its_waiting_replica_back_to_catch_up() {
    let mut state = waiting_cluster(&["a", "b", "c"], 1, 60_000);
    let replica = state.allocation["u1"][0].replicas[0].clone();
    let others: Vec<&str> = ["a", "b", "c"]
        .into_iter()
        .filter(|id| *id != replica)
        .collect();
    live_at(&mut state, &others, 2000, 50);
    live_at(&mut state, &["a", "b", "c"], 30_000, 51);

    let copies = &state.allocation["u1"][0];
    assert_eq!(copies.replicas, vec![replica.clone()], "{copies:?}");
    assert!(state.left.is_empty());
    assert!(matches!(
        state.replicas("u1", 0)[..],
        [ShardState::Initializing(member)] if member.id == replica
    ));
}

#[test]
fn a_replica_goes_to_another_node_once_the_delay_passes() {
    let mut state = waiting_cluster(&["a", "b", "c"], 1, 60_000);
    let replica = state.allocation["u1"][0].replicas[0].clone();
    let others: Vec<&str> = ["a", "b", "c"]
        .into_iter()
        .filter(|id| *id != replica)
        .collect();
    live_at(&mut state, &others, 2000, 50);
    state.apply(&Command::Tick(61_999), 51);
    assert_eq!(state.allocation["u1"][0].replicas, vec![replica.clone()]);

    state.apply(&Command::Tick(62_000), 52);
    let copies = &state.allocation["u1"][0];
    assert_eq!(copies.replicas.len(), 1, "{copies:?}");
    assert_ne!(copies.replicas[0], replica, "{copies:?}");
    assert_eq!(state.next_expiry(), None);
}

#[test]
fn a_primary_that_leaves_hands_over_and_waits_as_a_replica() {
    let mut state = waiting_cluster(&["a", "b", "c"], 1, 60_000);
    let copies = state.allocation["u1"][0].clone();
    let (primary, replica) = (copies.primary.clone().unwrap(), copies.replicas[0].clone());
    let others: Vec<&str> = ["a", "b", "c"]
        .into_iter()
        .filter(|id| *id != primary)
        .collect();
    live_at(&mut state, &others, 2000, 50);

    let copies = &state.allocation["u1"][0];
    assert_eq!(copies.primary.as_ref(), Some(&replica), "{copies:?}");
    assert_eq!(copies.term, 2);
    assert_eq!(copies.replicas, vec![primary], "{copies:?}");
}

#[test]
fn a_removed_node_is_not_waited_for() {
    let mut state = waiting_cluster(&["a", "b", "c"], 1, 60_000);
    let replica = state.allocation["u1"][0].replicas[0].clone();
    let others: Vec<&str> = ["a", "b", "c"]
        .into_iter()
        .filter(|id| *id != replica)
        .collect();
    live_at(&mut state, &others, 2000, 50);
    state.apply(&Command::Remove(replica.clone()), 51);

    let copies = &state.allocation["u1"][0];
    assert_eq!(copies.replicas.len(), 1, "{copies:?}");
    assert_ne!(copies.replicas[0], replica, "{copies:?}");
}

#[test]
fn live_without_a_clock_leaves_at_the_last_clock() {
    let mut state = waiting_cluster(&["a", "b", "c"], 1, 60_000);
    let replica = state.allocation["u1"][0].replicas[0].clone();
    let others: Vec<&str> = ["a", "b", "c"]
        .into_iter()
        .filter(|id| *id != replica)
        .collect();
    live(&mut state, &others, 50);
    assert_eq!(state.left.get(&replica), Some(&1000));
    assert_eq!(state.allocation["u1"][0].replicas, vec![replica]);
}
