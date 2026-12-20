use std::collections::BTreeSet;

use rstest::rstest;

use super::*;

fn member(id: &str, roles: &[&str]) -> Member {
    Member {
        id: id.to_owned(),
        name: format!("node-{id}"),
        raft_id: crate::raft_id(id),
        transport: format!("{id}:9300"),
        http: format!("{id}:9200"),
        roles: roles.iter().map(|role| (*role).to_owned()).collect(),
        ..Member::default()
    }
}

fn index(name: &str, shards: u32) -> IndexShards {
    IndexShards {
        name: name.to_owned(),
        shards,
        replicas: 0,
        delayed_ms: 0,
        ..IndexShards::default()
    }
}

fn metadata(indices: &[(&str, u32)]) -> Command {
    Command::Metadata(Metadata {
        files: BTreeMap::new(),
        disk: crate::state::disk::Thresholds::default(),
        filters: crate::state::filter::Filters::default(),
        awareness: crate::state::awareness::Awareness::default(),
        indices: indices
            .iter()
            .map(|(uuid, shards)| ((*uuid).to_owned(), index(uuid, *shards)))
            .collect(),
    })
}

/// The node of each shard's primary.
fn primaries(state: &ClusterState, uuid: &str) -> Vec<Option<String>> {
    state.allocation[uuid]
        .iter()
        .map(|copies| copies.primary.clone())
        .collect()
}

fn joined(ids: &[&str]) -> ClusterState {
    let mut state = ClusterState::default();
    for (version, id) in (1..).zip(ids) {
        state.apply(
            &Command::Join(member(id, &["cluster_manager", "data"])),
            version,
        );
    }
    state
}

#[test]
fn bootstrap_sets_the_uuid_once() {
    let mut state = ClusterState::default();
    state.apply(
        &Command::Bootstrap {
            cluster_uuid: "first".to_owned(),
        },
        1,
    );
    state.apply(
        &Command::Bootstrap {
            cluster_uuid: "second".to_owned(),
        },
        2,
    );
    assert_eq!(state.cluster_uuid, "first");
    assert_eq!(state.version, 2);
}

#[test]
fn a_joined_node_is_live() {
    let state = joined(&["a"]);
    assert!(state.live.contains("a"));
    assert_eq!(state.live_members().count(), 1);
}

#[test]
fn shards_spread_over_data_nodes_evenly_in_node_id_order() {
    let mut state = joined(&["b", "a", "c"]);
    state.apply(&metadata(&[("u1", 4)]), 10);
    assert_eq!(
        primaries(&state, "u1"),
        ["a", "b", "c", "a"].map(|id| Some(id.to_owned()))
    );
}

#[test]
fn a_second_index_fills_the_emptiest_nodes_first() {
    let mut state = joined(&["a", "b", "c"]);
    state.apply(&metadata(&[("u1", 1)]), 10);
    state.apply(&metadata(&[("u1", 1), ("u2", 2)]), 11);
    assert_eq!(
        primaries(&state, "u2"),
        ["b", "c"].map(|id| Some(id.to_owned()))
    );
    assert_eq!(primaries(&state, "u1"), [Some("a".to_owned())]);
}

#[rstest]
#[case::coordinating_only(&[])]
#[case::manager_only(&["cluster_manager"])]
fn nodes_without_the_data_role_get_no_shards(#[case] roles: &[&str]) {
    let mut state = joined(&["a"]);
    state.apply(&Command::Join(member("0", roles)), 5);
    state.apply(&metadata(&[("u1", 3)]), 10);
    assert!(state.shards_of("0").is_empty());
    assert_eq!(state.shards_of("a").len(), 3);
}

#[test]
fn shards_wait_unassigned_until_a_data_node_is_live() {
    let mut state = ClusterState::default();
    state.apply(&Command::Join(member("m", &["cluster_manager"])), 1);
    state.apply(&metadata(&[("u1", 2)]), 2);
    assert_eq!(primaries(&state, "u1"), [None, None]);
    assert_eq!(state.shard("u1", 0), ShardState::Unassigned);
    state.apply(&Command::Join(member("d", &["data"])), 3);
    assert_eq!(state.shards_of("d").len(), 2);
}

#[test]
fn a_shard_stays_on_its_node_while_the_node_is_away() {
    let mut state = joined(&["a", "b"]);
    state.apply(&metadata(&[("u1", 2)]), 10);
    state.apply(&Command::Live(BTreeSet::from(["a".to_owned()])), 11);
    assert_eq!(
        state.allocated("u1", 1).map(|member| member.id.as_str()),
        Some("b")
    );
    assert_eq!(state.shard("u1", 1), ShardState::Unassigned);
    assert!(matches!(state.shard("u1", 0), ShardState::Started(member) if member.id == "a"));
    state.apply(
        &Command::Live(BTreeSet::from(["a".to_owned(), "b".to_owned()])),
        12,
    );
    assert!(matches!(state.shard("u1", 1), ShardState::Started(member) if member.id == "b"));
}

#[test]
fn live_ignores_unknown_nodes() {
    let mut state = joined(&["a"]);
    state.apply(
        &Command::Live(BTreeSet::from(["a".to_owned(), "ghost".to_owned()])),
        5,
    );
    assert_eq!(state.live, BTreeSet::from(["a".to_owned()]));
}

#[test]
fn a_deleted_index_loses_its_allocation() {
    let mut state = joined(&["a"]);
    state.apply(&metadata(&[("u1", 1), ("u2", 1)]), 10);
    state.apply(&metadata(&[("u2", 1)]), 11);
    assert!(!state.allocation.contains_key("u1"));
    assert_eq!(state.shards_of("a"), BTreeSet::from([("u2".to_owned(), 0)]));
}

#[test]
fn every_node_that_applies_the_same_log_holds_the_same_state() {
    let log = [
        Command::Bootstrap {
            cluster_uuid: "c".to_owned(),
        },
        Command::Join(member("x", &["data"])),
        Command::Join(member("y", &["data", "cluster_manager"])),
        metadata(&[("u1", 5), ("u2", 3)]),
        Command::Live(BTreeSet::from(["y".to_owned()])),
        metadata(&[("u1", 5), ("u2", 3), ("u3", 2)]),
    ];
    let replay = || {
        let mut state = ClusterState::default();
        for (version, command) in (1..).zip(&log) {
            state.apply(command, version);
        }
        state
    };
    assert_eq!(replay(), replay());
    assert_eq!(
        primaries(&replay(), "u3"),
        [Some("y".to_owned()), Some("y".to_owned())]
    );
}

#[rstest]
#[case(&["data"], true, false)]
#[case(&["cluster_manager"], false, true)]
#[case(&["master", "data"], true, true)]
#[case(&[], false, false)]
fn roles_decide_data_and_manager(
    #[case] roles: &[&str],
    #[case] data: bool,
    #[case] manager: bool,
) {
    let member = member("n", roles);
    assert_eq!((member.is_data(), member.is_manager()), (data, manager));
}

#[test]
fn a_removed_node_is_no_member_and_no_longer_excluded() {
    let mut state = joined(&["a", "b"]);
    state.apply(&Command::Exclude(BTreeSet::from(["b".to_owned()])), 5);
    assert_eq!(state.voting_exclusions, BTreeSet::from(["b".to_owned()]));
    state.apply(&Command::Remove("b".to_owned()), 6);
    assert!(!state.members.contains_key("b"));
    assert!(!state.live.contains("b"));
    assert!(state.voting_exclusions.is_empty());
}

#[test]
fn exclusions_are_replaced_as_a_whole() {
    let mut state = joined(&["a", "b", "c"]);
    state.apply(
        &Command::Exclude(BTreeSet::from(["b".to_owned(), "c".to_owned()])),
        5,
    );
    state.apply(&Command::Exclude(BTreeSet::new()), 6);
    assert!(state.voting_exclusions.is_empty());
}
