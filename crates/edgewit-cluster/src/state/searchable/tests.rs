use std::collections::BTreeMap;

use rstest::rstest;

use super::*;
use crate::state::{
    Command, Metadata,
    disk::DiskUsage,
    explain::{Ask, Deciders},
};

fn member(id: &str, roles: &[&str], version: &str) -> Member {
    Member {
        id: id.to_owned(),
        roles: roles.iter().map(|role| (*role).to_owned()).collect(),
        version: version.to_owned(),
        ..Member::default()
    }
}

/// Nodes `d1` and `d2` with the `data` role, `w1` and `w2` with `warm`, and `m` with neither, all of `version`; the
/// ordinary index `hot` of four shards and `cold`, searched from a snapshot, of two, with `replicas` each.
fn cluster(version: &str, replicas: u32) -> ClusterState {
    let mut state = ClusterState::default();
    let nodes = [
        member("d1", &["data"], version),
        member("d2", &["data"], version),
        member("w1", &["warm"], version),
        member("w2", &["warm"], version),
        member("m", &["cluster_manager"], version),
    ];
    for (at, node) in (1..).zip(nodes) {
        state.apply(&Command::Join(node), at);
    }
    let index = |name: &str, shards, searchable| {
        let index = IndexShards {
            name: name.to_owned(),
            shards,
            replicas,
            searchable,
            ..IndexShards::default()
        };
        (name.to_owned(), index)
    };
    let metadata = Metadata {
        indices: BTreeMap::from([index("hot", 4, false), index("cold", 2, true)]),
        ..Metadata::default()
    };
    state.apply(&Command::Metadata(metadata), 6);
    state
}

const NOW: &str = env!("CARGO_PKG_VERSION");

/// Every node that holds a copy of `index`, each once.
fn holders(state: &ClusterState, index: &str) -> Vec<String> {
    let mut nodes: Vec<String> = state.allocation[index]
        .iter()
        .flat_map(|copies| copies.primary.iter().chain(&copies.replicas).cloned())
        .collect();
    nodes.sort();
    nodes.dedup();
    nodes
}

fn live(state: &mut ClusterState, live: &[&str]) {
    let live = live.iter().map(|id| (*id).to_owned()).collect();
    state.apply(&Command::LiveAt { live, at: 1 }, 7);
}

#[rstest]
#[case::without_replicas(0)]
#[case::with_a_replica(1)]
fn each_kind_of_index_goes_to_its_kind_of_node(#[case] replicas: u32) {
    let state = cluster(NOW, replicas);
    assert_eq!(holders(&state, "hot"), ["d1", "d2"]);
    assert_eq!(holders(&state, "cold"), ["w1", "w2"]);
    assert!(state.searches_snapshots());
}

#[test]
fn no_node_without_the_data_role_holds_a_shard_before_every_node_knows() {
    let state = cluster("7.10.0", 0);
    assert_eq!(holders(&state, "hot"), ["d1", "d2"]);
    assert!(!state.is_holder(&state.members["w1"]) && state.is_holder(&state.members["d1"]));
    assert!(!state.searches_snapshots());
}

#[test]
fn a_lost_nodes_shards_start_again_on_another_warm_node() {
    let mut state = cluster(NOW, 0);
    live(&mut state, &["d1", "d2", "w2"]);
    assert_eq!(holders(&state, "cold"), ["w2"]);
    let mut terms: Vec<u64> = state.allocation["cold"].iter().map(|c| c.term).collect();
    terms.sort_unstable();
    assert_eq!(terms, [1, 2]);
    // An ordinary shard waits for its node: its documents are there.
    live(&mut state, &["d1", "w2"]);
    assert_eq!(holders(&state, "hot"), ["d1", "d2"]);
    live(&mut state, &["d1", "d2"]);
    assert_eq!(holders(&state, "cold"), Vec::<String>::new());
    assert!(!state.searches_snapshots());
    live(&mut state, &["d1", "d2", "w1"]);
    assert_eq!(holders(&state, "cold"), ["w1"]);
}

#[test]
fn a_replica_that_is_not_in_sync_takes_over() {
    let mut state = cluster(NOW, 1);
    let before = state.allocation["cold"][0].clone();
    assert!(before.in_sync.is_empty());
    let primary = before.primary.unwrap();
    let rest: Vec<&str> = ["d1", "d2", "w1", "w2"]
        .into_iter()
        .filter(|id| *id != primary)
        .collect();
    live(&mut state, &rest);
    let after = &state.allocation["cold"][0];
    assert_eq!(after.primary.as_ref(), before.replicas.first());
    assert_eq!((after.term, after.replicas.len()), (before.term + 1, 0));
}

#[rstest]
#[case::cold_on_data(
    "cold",
    "d1",
    Some("Shard pool: [REMOTE_CAPABLE], node pool: [LOCAL_ONLY]")
)]
#[case::hot_on_warm(
    "hot",
    "w1",
    Some("Shard pool: [LOCAL_ONLY], node pool: [REMOTE_CAPABLE]")
)]
#[case::cold_on_warm("cold", "w1", None)]
#[case::hot_on_data("hot", "d1", None)]
fn a_node_of_the_other_kind_is_explained(
    #[case] index: &str,
    #[case] node: &str,
    #[case] pools: Option<&str>,
) {
    let state = cluster(NOW, 0);
    let (index, node) = (index.to_owned(), node.to_owned());
    let deciders = Deciders::new(&state).decide(&index, 0, &Copies::default(), &node, Ask::Remain);
    let refused: Vec<_> = deciders.iter().filter(|decider| !decider.yes).collect();
    let expected = pools.map(|pools| format!("Routing pools are incompatible. {pools}"));
    assert_eq!(
        refused.first().map(|decider| &decider.explanation),
        expected.as_ref()
    );
    assert!(refused.iter().all(|decider| decider.name == "target_pool"));
}

#[test]
fn a_full_disk_keeps_only_ordinary_shards_away() {
    let mut state = cluster(NOW, 0);
    let full = DiskUsage {
        total: 100,
        free: 1,
    };
    let disks = ["d1", "d2", "w1", "w2"].map(|node| (node.to_owned(), full));
    state.apply(&Command::Disk(BTreeMap::from(disks)), 7);
    live(&mut state, &["d1", "d2", "w2"]);
    assert_eq!(holders(&state, "cold"), ["w2"]);
    let node = "w2".to_owned();
    for (index, yes) in [("cold", true), ("hot", false)] {
        let deciders = Deciders::new(&state).decide(
            &index.to_owned(),
            0,
            &Copies::default(),
            &node,
            Ask::Remain,
        );
        let disk = deciders.iter().find(|d| d.name == "disk_threshold");
        assert_eq!(disk.unwrap().yes, yes, "{index}");
    }
    // Nor do they leave it, but for a node that has none.
    live(&mut state, &["d1", "d2", "w1", "w2"]);
    assert_eq!(holders(&state, "cold"), ["w1", "w2"]);
}
