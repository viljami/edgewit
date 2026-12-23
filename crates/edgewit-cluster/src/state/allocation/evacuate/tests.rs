use std::collections::BTreeMap;

use rstest::rstest;

use crate::state::{ClusterState, Command, CopyOf, IndexShards, Member, Metadata, disk::DiskUsage};

fn member(id: &str) -> Member {
    Member {
        id: id.to_owned(),
        name: id.to_owned(),
        roles: vec!["data".to_owned()],
        version: "3.18.0".to_owned(),
        ..Member::default()
    }
}

fn used(percent: u64) -> DiskUsage {
    DiskUsage {
        total: 1000,
        free: 1000 - percent * 10,
    }
}

/// Marks every replica of `u1` in sync.
fn all_in_sync(state: &mut ClusterState, version: &mut u64) {
    let shards = state.allocation["u1"].clone();
    for (shard, copies) in (0..).zip(shards) {
        for node in copies.replicas {
            let copy = CopyOf {
                uuid: "u1".to_owned(),
                shard,
                node,
                term: copies.term,
            };
            state.apply(&Command::InSync(copy), *version);
            *version += 1;
        }
    }
}

/// Nodes `a`, `b` and `c` with index `u1` of three shards and one replica, every copy in sync: two copies a node.
fn settled() -> (ClusterState, u64) {
    let mut state = ClusterState::default();
    for (version, id) in (1..).zip(["a", "b", "c"]) {
        state.apply(&Command::Join(member(id)), version);
    }
    let index = IndexShards {
        name: "logs".to_owned(),
        shards: 3,
        replicas: 1,
        delayed_ms: 0,
        ..IndexShards::default()
    };
    let metadata = Metadata {
        indices: BTreeMap::from([("u1".to_owned(), index)]),
        ..Metadata::default()
    };
    state.apply(&Command::Metadata(metadata), 4);
    let mut version = 5;
    all_in_sync(&mut state, &mut version);
    (state, version)
}

fn disks(state: &mut ClusterState, percents: [u64; 3], version: &mut u64) {
    let disks = ["a", "b", "c"]
        .into_iter()
        .zip(percents)
        .map(|(node, percent)| (node.to_owned(), used(percent)));
    state.apply(&Command::Disk(disks.collect()), *version);
    *version += 1;
}

fn held_by(state: &ClusterState, node: &str) -> usize {
    state.allocation["u1"]
        .iter()
        .filter(|copies| {
            copies.primary.as_deref() == Some(node) || copies.replicas.iter().any(|id| id == node)
        })
        .count()
}

fn moves(state: &ClusterState) -> Vec<(String, String)> {
    state.allocation["u1"]
        .iter()
        .filter_map(|copies| copies.moving.as_ref())
        .map(|moving| (moving.from.clone(), moving.to.clone()))
        .collect()
}

#[rstest]
#[case::below_low([10, 10, 10], None)]
#[case::past_low_only([86, 10, 10], None)]
#[case::past_high([91, 10, 80], Some(("a", "b")))]
#[case::past_flood_stage_to_the_node_below_low([96, 86, 10], Some(("a", "c")))]
#[case::nowhere_to_go([91, 86, 86], None)]
fn a_copy_moves_off_a_disk_past_the_high_watermark(
    #[case] percents: [u64; 3],
    #[case] expected: Option<(&str, &str)>,
) {
    let (mut state, mut version) = settled();
    disks(&mut state, percents, &mut version);
    let expected: Vec<(String, String)> = expected
        .into_iter()
        .map(|(from, to)| (from.to_owned(), to.to_owned()))
        .collect();
    assert_eq!(moves(&state), expected);
}

#[test]
fn a_full_node_is_emptied_one_copy_at_a_time_replicas_first() {
    let (mut state, mut version) = settled();
    disks(&mut state, [91, 10, 10], &mut version);
    let replica_first = state.allocation["u1"]
        .iter()
        .find(|copies| copies.moving.is_some())
        .expect("a move");
    assert!(
        replica_first.replicas.iter().any(|node| node == "a"),
        "{replica_first:?}"
    );
    for _ in 0..4 {
        all_in_sync(&mut state, &mut version);
        // Settling one move starts the next until `a` holds nothing.
        state.apply(&Command::Tick(version), version);
        version += 1;
    }
    assert_eq!(held_by(&state, "a"), 0);
    assert_eq!(held_by(&state, "b") + held_by(&state, "c"), 6);
    assert!(moves(&state).is_empty());
}

#[test]
fn nothing_moves_while_a_member_runs_a_version_that_would_not() {
    let (mut state, mut version) = settled();
    let old = Member {
        version: "3.15.0".to_owned(),
        ..member("c")
    };
    state.apply(&Command::Join(old), version);
    version += 1;
    disks(&mut state, [91, 10, 10], &mut version);
    assert!(moves(&state).is_empty());
}

/// Publishes the metadata of `state` again with the cluster filters `settings` set.
fn cluster_filters(state: &mut ClusterState, settings: &[(&str, &str)], version: &mut u64) {
    let mut metadata = state.metadata.clone();
    metadata.filters = crate::state::filter::Filters::from_settings(
        "cluster.routing.allocation.",
        settings.iter().map(|(key, value)| (*key, *value)),
    );
    state.apply(&Command::Metadata(metadata), *version);
    *version += 1;
}

/// Settles moves until none is left, at most `rounds` times.
fn settle_moves(state: &mut ClusterState, version: &mut u64, rounds: usize) {
    for _ in 0..rounds {
        all_in_sync(state, version);
        state.apply(&Command::Tick(*version), *version);
        *version += 1;
    }
}

#[test]
fn an_excluded_node_is_emptied_like_a_full_one() {
    let (mut state, mut version) = settled();
    cluster_filters(
        &mut state,
        &[("cluster.routing.allocation.exclude._name", "a")],
        &mut version,
    );
    assert_eq!(moves(&state).len(), 1, "one move at a time");
    settle_moves(&mut state, &mut version, 4);
    assert_eq!(held_by(&state, "a"), 0);
    assert!(moves(&state).is_empty());
    // Lifting the exclusion lets counts even out again.
    cluster_filters(&mut state, &[], &mut version);
    settle_moves(&mut state, &mut version, 4);
    assert_eq!(held_by(&state, "a"), 2);
}

#[test]
fn a_required_attribute_keeps_new_copies_on_the_nodes_that_have_it() {
    let mut state = ClusterState::default();
    for (version, id) in (1..).zip(["a", "b", "c"]) {
        let mut member = member(id);
        if id != "a" {
            member
                .attributes
                .insert("temp".to_owned(), "hot".to_owned());
        }
        state.apply(&Command::Join(member), version);
    }
    let filters = crate::state::filter::Filters::from_settings(
        "index.routing.allocation.",
        [("index.routing.allocation.require.temp", "hot")],
    );
    let index = IndexShards {
        name: "logs".to_owned(),
        shards: 3,
        replicas: 1,
        delayed_ms: 0,
        filters,
        ..IndexShards::default()
    };
    let metadata = Metadata {
        indices: BTreeMap::from([("u1".to_owned(), index)]),
        ..Metadata::default()
    };
    state.apply(&Command::Metadata(metadata), 4);
    assert_eq!(held_by(&state, "a"), 0);
    assert_eq!(held_by(&state, "b") + held_by(&state, "c"), 6);
}

#[test]
fn filters_wait_for_every_member_to_apply_them() {
    let (mut state, mut version) = settled();
    let old = Member {
        version: "3.17.0".to_owned(),
        ..member("c")
    };
    state.apply(&Command::Join(old), version);
    version += 1;
    cluster_filters(
        &mut state,
        &[("cluster.routing.allocation.exclude._name", "a")],
        &mut version,
    );
    assert!(moves(&state).is_empty());
}

/// Joins `a`, `b` and `c` again, running 3.19, in the given zones.
fn zones(state: &mut ClusterState, zones: [&str; 3], version: &mut u64) {
    for (id, zone) in ["a", "b", "c"].into_iter().zip(zones) {
        let mut member = Member {
            version: "3.19.0".to_owned(),
            ..member(id)
        };
        member.attributes.insert("zone".to_owned(), zone.to_owned());
        state.apply(&Command::Join(member), *version);
        *version += 1;
    }
}

/// Publishes the metadata of `state` again with the awareness `settings` set.
fn awareness(state: &mut ClusterState, settings: &[(&str, &str)], version: &mut u64) {
    let mut metadata = state.metadata.clone();
    metadata.awareness = crate::state::awareness::Awareness::from_settings(
        settings.iter().map(|(key, value)| (*key, *value)),
    );
    state.apply(&Command::Metadata(metadata), *version);
    *version += 1;
}

#[test]
fn awareness_moves_copies_until_each_zone_holds_one_of_each_shard() {
    let (mut state, mut version) = settled();
    zones(&mut state, ["z1", "z1", "z2"], &mut version);
    awareness(
        &mut state,
        &[("cluster.routing.allocation.awareness.attributes", "zone")],
        &mut version,
    );
    settle_moves(&mut state, &mut version, 6);
    assert!(moves(&state).is_empty());
    for copies in &state.allocation["u1"] {
        let on_c = copies.primary.iter().chain(&copies.replicas);
        assert_eq!(on_c.filter(|node| *node == "c").count(), 1, "{copies:?}");
        assert_eq!(copies.replicas.len(), 1);
    }
}

#[test]
fn a_forced_zone_without_nodes_leaves_new_replicas_unassigned() {
    let (mut state, mut version) = settled();
    zones(&mut state, ["z1", "z1", "z1"], &mut version);
    awareness(
        &mut state,
        &[
            ("cluster.routing.allocation.awareness.attributes", "zone"),
            (
                "cluster.routing.allocation.awareness.force.zone.values",
                "z1,z2",
            ),
        ],
        &mut version,
    );
    let mut metadata = state.metadata.clone();
    let mut index = metadata.indices["u1"].clone();
    index.name = "metrics".to_owned();
    metadata.indices.insert("u2".to_owned(), index);
    state.apply(&Command::Metadata(metadata), version);
    let shards = &state.allocation["u2"];
    assert!(shards.iter().all(|copies| copies.primary.is_some()));
    assert!(shards.iter().all(|copies| copies.replicas.is_empty()));
    // The copies already there stay: they have nowhere better to go.
    assert!(
        state.allocation["u1"]
            .iter()
            .all(|copies| copies.replicas.len() == 1)
    );
    assert!(moves(&state).is_empty());
}

/// The only copy of a shard is on the node that left: no other node could copy it.
#[test]
fn a_primary_on_a_node_that_left_stays() {
    let (mut state, mut version) = settled();
    let mut metadata = state.metadata.clone();
    metadata.indices.get_mut("u1").unwrap().replicas = 0;
    state.apply(&Command::Metadata(metadata), version);
    version += 1;
    let filter = ("cluster.routing.allocation.exclude._name", "other");
    cluster_filters(&mut state, &[filter], &mut version);
    assert_eq!(held_by(&state, "a"), 1);

    let live = ["b", "c"].map(str::to_owned);
    state.apply(&Command::Live(live.into()), version);
    assert_eq!(held_by(&state, "a"), 1);
    assert!(moves(&state).is_empty());
}
