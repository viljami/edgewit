use std::collections::BTreeMap;

use rstest::rstest;

use super::*;
use crate::state::{Command, CopyOf, IndexShards, Member, Metadata, search::Wanted};

const INDEX: &str = "logs";

fn member(id: &str, roles: &[&str]) -> Member {
    Member {
        id: id.to_owned(),
        roles: roles.iter().map(|role| (*role).to_owned()).collect(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        ..Member::default()
    }
}

fn index(tier: Option<Tier>, replicas: u32) -> IndexShards {
    IndexShards {
        name: INDEX.to_owned(),
        shards: 1,
        replicas,
        tier,
        ..IndexShards::default()
    }
}

fn publish(state: &mut ClusterState, index: IndexShards) {
    let metadata = Metadata {
        indices: BTreeMap::from([(INDEX.to_owned(), index)]),
        ..Metadata::default()
    };
    state.apply(&Command::Metadata(metadata), state.version + 1);
}

/// A cluster of `nodes`, by id and roles, with an index of one shard and `replicas`, all in sync.
fn cluster(nodes: &[(&str, &[&str])], replicas: u32) -> ClusterState {
    let mut state = ClusterState::default();
    for (id, roles) in nodes {
        state.apply(&Command::Join(member(id, roles)), state.version + 1);
    }
    publish(&mut state, index(None, replicas));
    copied(&mut state);
    state
}

/// Every replica holds what its primary does.
fn copied(state: &mut ClusterState) {
    let copies = state.allocation[INDEX][0].clone();
    for node in copies.replicas {
        let copy = CopyOf {
            uuid: INDEX.to_owned(),
            shard: 0,
            node,
            term: copies.term,
        };
        state.apply(&Command::InSync(copy), state.version + 1);
    }
}

/// The node of the primary and those of the replicas.
fn places(state: &ClusterState) -> (&str, Vec<&str>) {
    let copies = &state.allocation[INDEX][0];
    let replicas = copies.replicas.iter().map(String::as_str).collect();
    (copies.primary.as_deref().unwrap_or("none"), replicas)
}

/// How many copies are there, on the way and still to go, the target of those on the way, and whether that is all.
fn progress(state: &ClusterState) -> (usize, usize, usize, Vec<String>, bool) {
    let progress = state.tiering(INDEX).expect("progress");
    let running = progress.running.len();
    let to = progress.running.into_iter().map(|moving| moving.to);
    (
        progress.succeeded,
        running,
        progress.pending,
        to.collect(),
        progress.is_done,
    )
}

const DATA: &[&str] = &["data"];
const WARM: &[&str] = &["warm"];

#[test]
fn the_primary_moves_first_and_the_replica_starts_again_beside_it() {
    let nodes = [("d1", DATA), ("d2", DATA), ("w1", WARM), ("w2", WARM)];
    let mut state = cluster(&nodes, 1);
    assert_eq!(places(&state), ("d1", vec!["d2"]));
    publish(&mut state, index(Some(Tier::Warm), 1));
    assert_eq!(places(&state), ("d1", vec!["d2", "w1"]));
    assert_eq!(progress(&state), (0, 1, 1, vec!["w1".to_owned()], false));
    copied(&mut state);
    assert_eq!(places(&state), ("w1", vec!["w2"]));
    assert_eq!(progress(&state), (1, 1, 0, vec!["w2".to_owned()], false));
    copied(&mut state);
    assert_eq!(places(&state), ("w1", vec!["w2"]));
    assert_eq!(progress(&state), (2, 0, 0, vec![], true));
}

#[test]
fn a_replica_without_a_node_of_the_tier_does_not_hold_the_move_up() {
    let mut state = cluster(&[("d1", DATA), ("d2", DATA), ("w1", WARM)], 1);
    publish(&mut state, index(Some(Tier::Warm), 1));
    copied(&mut state);
    assert_eq!(places(&state), ("w1", vec![]));
    assert_eq!(progress(&state), (1, 0, 1, vec![], true));
}

#[test]
fn no_replica_takes_the_place_of_the_primary() {
    let mut state = cluster(&[("d1", DATA), ("w1", WARM)], 1);
    assert_eq!(places(&state), ("d1", vec![]));
    publish(&mut state, index(Some(Tier::Warm), 1));
    assert_eq!(places(&state), ("d1", vec!["w1"]));
    copied(&mut state);
    assert_eq!(places(&state), ("w1", vec![]));
}

#[test]
fn replicas_wait_until_the_primary_is_there() {
    let mut state = cluster(&[("d1", DATA), ("w1", WARM), ("w2", WARM)], 1);
    publish(&mut state, index(Some(Tier::Warm), 1));
    assert_eq!(places(&state), ("d1", vec!["w1"]));
    copied(&mut state);
    assert_eq!(places(&state), ("w1", vec!["w2"]));
}

#[test]
fn a_cancelled_move_leaves_the_replica_where_it_is() {
    let mut state = cluster(&[("d1", DATA), ("d3", DATA), ("w1", WARM)], 1);
    publish(&mut state, index(Some(Tier::Warm), 1));
    assert_eq!(places(&state), ("d1", vec!["d3", "w1"]));
    state.apply(&Command::Join(member("d2", DATA)), state.version + 1);
    publish(&mut state, index(Some(Tier::Hot), 1));
    assert_eq!(places(&state), ("d1", vec!["d3"]));
}

#[test]
fn a_replica_that_is_there_already_takes_over() {
    let mut state = cluster(&[("d1", DATA), ("x1", &["data", "warm"])], 1);
    assert_eq!(places(&state), ("d1", vec!["x1"]));
    let term = state.allocation[INDEX][0].term;
    publish(&mut state, index(Some(Tier::Warm), 1));
    assert_eq!(places(&state), ("x1", vec![]));
    assert_eq!(state.allocation[INDEX][0].term, term + 1);
}

#[test]
fn a_replica_that_misses_writes_does_not_take_over() {
    let mut state = cluster(&[("d1", DATA), ("x1", &["data", "warm"])], 1);
    let missed = CopyOf {
        uuid: INDEX.to_owned(),
        shard: 0,
        node: "x1".to_owned(),
        term: state.allocation[INDEX][0].term,
    };
    state.apply(&Command::Stale(missed), 9);
    publish(&mut state, index(Some(Tier::Warm), 1));
    assert_eq!(places(&state), ("d1", vec!["x1"]));
    assert!(!progress(&state).4);
    copied(&mut state);
    assert_eq!(places(&state), ("x1", vec![]));
}

#[test]
fn a_cancelled_move_stops_at_once() {
    let mut state = cluster(&[("d1", DATA), ("d2", DATA), ("w1", WARM)], 1);
    publish(&mut state, index(Some(Tier::Warm), 1));
    assert_eq!(places(&state), ("d1", vec!["d2", "w1"]));
    publish(&mut state, index(Some(Tier::Hot), 1));
    assert_eq!(places(&state), ("d1", vec!["d2"]));
    assert_eq!(state.allocation[INDEX][0].moving, None);
    assert_eq!(progress(&state), (2, 0, 0, vec![], true));
}

#[test]
fn a_warm_index_comes_back() {
    let mut state = cluster(&[("d1", DATA), ("d2", DATA), ("w1", WARM)], 1);
    publish(&mut state, index(Some(Tier::Warm), 1));
    copied(&mut state);
    publish(&mut state, index(Some(Tier::Hot), 1));
    assert!(!progress(&state).4);
    copied(&mut state);
    copied(&mut state);
    assert_eq!(places(&state), ("d1", vec!["d2"]));
    assert!(progress(&state).4);
}

#[test]
fn a_primary_whose_node_is_away_is_not_there() {
    let mut state = cluster(&[("d1", DATA), ("w1", WARM)], 0);
    publish(&mut state, index(Some(Tier::Warm), 0));
    copied(&mut state);
    assert!(progress(&state).4);
    let live = ["d1".to_owned()].into();
    state.apply(&Command::LiveAt { live, at: 1 }, 20);
    assert_eq!(progress(&state), (0, 0, 1, vec![], false));
}

#[rstest]
#[case::never_moved(None, false)]
#[case::only_searched(Some(Tier::Warm), true)]
fn an_index_with_nothing_to_move_is_done(#[case] tier: Option<Tier>, #[case] only: bool) {
    let mut state = cluster(&[("d1", DATA)], 0);
    let search = Wanted { copies: 0, only };
    publish(
        &mut state,
        IndexShards {
            search,
            ..index(tier, 0)
        },
    );
    assert!(progress(&state).4);
    assert!(state.tiering("other").is_none());
}
