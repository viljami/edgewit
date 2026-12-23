use std::collections::BTreeMap;

use rstest::rstest;

use super::*;
use crate::state::{Command, IndexShards, Member, Metadata};

/// Nodes `a` and `b`; index `u1` of two shards without replicas, one on each.
fn cluster() -> ClusterState {
    let mut state = ClusterState::default();
    for (version, id) in (1..).zip(["a", "b"]) {
        let member = Member {
            id: id.to_owned(),
            roles: vec!["data".to_owned()],
            ..Member::default()
        };
        state.apply(&Command::Join(member), version);
    }
    let index = IndexShards {
        name: "logs".to_owned(),
        shards: 2,
        ..IndexShards::default()
    };
    let indices = BTreeMap::from([("u1".to_owned(), index)]);
    let metadata = Metadata {
        indices,
        ..Metadata::default()
    };
    state.apply(&Command::Metadata(metadata), 3);
    state
}

/// The node, term and restored term of each primary of `u1`.
fn primaries(state: &ClusterState) -> Vec<(Option<&str>, u64, Option<u64>)> {
    let shards = state.allocation["u1"].iter();
    shards
        .map(|copies| (copies.primary.as_deref(), copies.term, copies.restored))
        .collect()
}

fn restore(state: &mut ClusterState, uuid: &str, all: bool) {
    let indices = vec![uuid.to_owned()];
    state.apply(&Command::Restore(Restore { indices, all }), 9);
}

fn only(state: &mut ClusterState, live: &[&str]) {
    let live = live.iter().map(|id| (*id).to_owned()).collect();
    state.apply(&Command::LiveAt { live, at: 1 }, 5);
}

#[rstest]
#[case::the_lost_ones(false, [(Some("a"), 1, None), (Some("a"), 2, Some(2))])]
#[case::every_one(true, [(Some("a"), 2, Some(2)), (Some("a"), 2, Some(2))])]
fn a_primary_whose_node_is_gone_starts_on_another(
    #[case] all: bool,
    #[case] expected: [(Option<&str>, u64, Option<u64>); 2],
) {
    let mut state = cluster();
    only(&mut state, &["a"]);
    assert_eq!(
        primaries(&state),
        [(Some("a"), 1, None), (Some("b"), 1, None)]
    );
    restore(&mut state, "other", all);
    assert_eq!(primaries(&state)[1], (Some("b"), 1, None));
    restore(&mut state, "u1", all);
    assert_eq!(primaries(&state), expected);
}

#[test]
fn without_a_node_the_primary_waits_and_keeps_its_term() {
    let mut state = cluster();
    only(&mut state, &[]);
    restore(&mut state, "u1", false);
    assert_eq!(primaries(&state), [(None, 1, Some(2)), (None, 1, Some(2))]);
    only(&mut state, &["b"]);
    assert_eq!(
        primaries(&state),
        [(Some("b"), 2, Some(2)), (Some("b"), 2, Some(2))]
    );
}

#[test]
fn the_replicas_of_a_restored_primary_are_copied_again() {
    let mut state = cluster();
    let mut metadata = state.metadata.clone();
    metadata.indices.get_mut("u1").unwrap().replicas = 1;
    state.apply(&Command::Metadata(metadata), 4);
    for copies in state.allocation.get_mut("u1").unwrap() {
        copies.in_sync = copies.replicas.iter().cloned().collect();
    }
    restore(&mut state, "u1", false);
    assert!(
        state.allocation["u1"]
            .iter()
            .all(|copies| copies.in_sync.len() == 1)
    );
    restore(&mut state, "u1", true);
    for copies in &state.allocation["u1"] {
        assert_eq!((copies.replicas.len(), copies.in_sync.len()), (1, 0));
    }
}
