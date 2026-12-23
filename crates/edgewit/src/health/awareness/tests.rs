use std::collections::BTreeSet;

use edgewit_cluster::{Command, Member, Metadata, state::IndexShards};

use super::*;

/// A data node in `zone`.
fn member(id: &str, zone: &str, roles: &[&str]) -> Member {
    Member {
        id: id.to_owned(),
        name: id.to_owned(),
        roles: roles.iter().map(|role| (*role).to_owned()).collect(),
        attributes: BTreeMap::from([("zone".to_owned(), zone.to_owned())]),
        ..Member::default()
    }
}

/// `n1` in zone `a`, `n2` and `n3` in `b`, a coordinating node in `c`, and one shard with two replicas.
fn cluster() -> ClusterState {
    let mut state = ClusterState::default();
    let members = [
        member("n1", "a", &["data"]),
        member("n2", "b", &["data"]),
        member("n3", "b", &["data"]),
        member("c1", "c", &[]),
    ];
    for (at, member) in (1..).zip(members) {
        state.apply(&Command::Join(member), at);
    }
    let index = IndexShards {
        name: "logs".to_owned(),
        shards: 1,
        replicas: 2,
        ..IndexShards::default()
    };
    let metadata = Metadata {
        indices: BTreeMap::from([("u1".to_owned(), index)]),
        ..Metadata::default()
    };
    state.apply(&Command::Metadata(metadata), 9);
    state
}

/// The shards of one value: active, initializing and relocating, and its nodes.
fn held(active: u64, initializing: u64, relocating: u64, nodes: u64) -> Held {
    Held {
        active,
        initializing,
        relocating,
        nodes,
    }
}

#[test]
fn each_value_counts_the_shards_on_its_live_data_nodes() {
    let mut state = cluster();
    // The replicas are still copying.
    let primary = &state.copies("u1", 0).expect("copies").primary;
    let zone = if primary.as_deref() == Some("n1") {
        "a"
    } else {
        "b"
    };
    let expected = if zone == "a" {
        [("a", held(1, 0, 0, 1)), ("b", held(0, 2, 0, 2))]
    } else {
        [("a", held(0, 1, 0, 1)), ("b", held(1, 1, 0, 2))]
    };
    let expected = expected.map(|(value, held)| (value.to_owned(), held));
    assert_eq!(of_cluster(&state, "zone"), BTreeMap::from(expected));
    assert_eq!(of_cluster(&state, "rack"), BTreeMap::new());

    let live = ["n1", "c1"].map(str::to_owned);
    state.apply(&Command::Live(BTreeSet::from(live)), 10);
    let left: Vec<String> = of_cluster(&state, "zone").into_keys().collect();
    assert_eq!(left, ["a"]);
}

#[test]
fn a_shard_that_moves_is_relocating_where_it_was() {
    let mut state = cluster();
    let shard = state.metadata.indices.get_mut("u1").expect("the index");
    shard.replicas = 0;
    let copies = state
        .allocation
        .values_mut()
        .flat_map(|shards| shards.iter_mut());
    for copies in copies {
        copies.primary = Some("n1".to_owned());
        copies.replicas = vec!["n2".to_owned()];
        copies.in_sync = BTreeSet::from(["n1".to_owned()]);
        copies.moving = Some(edgewit_cluster::state::Move {
            from: "n1".to_owned(),
            to: "n2".to_owned(),
        });
    }
    let expected = [("a", held(0, 0, 1, 1)), ("b", held(0, 1, 0, 2))];
    let expected = expected.map(|(value, held)| (value.to_owned(), held));
    assert_eq!(of_cluster(&state, "zone"), BTreeMap::from(expected));
}
