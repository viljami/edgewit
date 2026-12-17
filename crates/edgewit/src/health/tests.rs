use std::collections::{BTreeMap, BTreeSet};

use edgewit_cluster::{ClusterState, Command, Member, Metadata, state::IndexShards};
use rstest::rstest;

use super::{Health, Status};

fn member(id: &str, roles: &[&str]) -> Member {
    Member {
        id: id.to_owned(),
        name: id.to_owned(),
        roles: roles.iter().map(|role| (*role).to_owned()).collect(),
        ..Member::default()
    }
}

/// A cluster of `data` data nodes and one coordinating-only node with one index of `shards` shards.
fn cluster(data: &[&str], shards: u32, replicas: u32) -> ClusterState {
    let mut state = ClusterState::default();
    let mut version = 0;
    let mut apply = |command: Command| {
        version += 1;
        state.apply(&command, version);
    };
    for id in data {
        apply(Command::Join(member(id, &["data", "cluster_manager"])));
    }
    apply(Command::Join(member("coordinator", &[])));
    apply(Command::Metadata(Metadata {
        files: BTreeMap::new(),
        indices: BTreeMap::from([(
            "uuid".to_owned(),
            IndexShards {
                name: "logs".to_owned(),
                shards,
                replicas,
            },
        )]),
    }));
    state
}

#[test]
fn every_primary_started_is_green() {
    let health = Health::of_cluster(&cluster(&["a", "b"], 4, 0));

    assert_eq!(health.status, Status::Green);
    assert_eq!((health.nodes, health.data_nodes), (3, 2));
    assert_eq!(
        (health.primaries, health.active, health.unassigned),
        (4, 4, 0)
    );
}

#[test]
fn a_gone_node_turns_its_primaries_unassigned_and_the_cluster_red() {
    let mut state = cluster(&["a", "b"], 4, 0);
    let live = BTreeSet::from(["a".to_owned(), "coordinator".to_owned()]);
    state.apply(&Command::Live(live), 100);

    let health = Health::of_cluster(&state);

    assert_eq!(health.status, Status::Red);
    assert_eq!((health.nodes, health.data_nodes), (2, 1));
    assert_eq!((health.primaries, health.unassigned), (2, 2));
    assert!((health.active_percent() - 50.0).abs() < f64::EPSILON);
}

#[rstest]
#[case::one_replica(1, 3)]
#[case::two_replicas(2, 6)]
fn replicas_are_unassigned_and_the_cluster_yellow(#[case] replicas: u32, #[case] unassigned: u64) {
    let health = Health::of_cluster(&cluster(&["a"], 3, replicas));

    assert_eq!(health.status, Status::Yellow);
    assert_eq!(health.unassigned, unassigned);
}
