use std::collections::{BTreeMap, BTreeSet};

use edgewit_cluster::{
    ClusterState, Member, Metadata,
    state::{
        Copies, IndexShards,
        disk::{DiskUsage, Thresholds},
    },
};
use rstest::rstest;

use super::changes;

fn used(percent: u64) -> DiskUsage {
    DiskUsage {
        total: 1000,
        free: 1000 - percent * 10,
    }
}

/// Data nodes `a`, `b` and `c` at `percents` used; index `u1` (`logs`) has copies on `a` and `b`, `u2` (`metrics`)
/// on `c`.
fn state(percents: &[(&str, u64)]) -> ClusterState {
    let mut state = ClusterState::default();
    for id in ["a", "b", "c"] {
        let member = Member {
            id: id.to_owned(),
            roles: vec!["data".to_owned()],
            ..Member::default()
        };
        state.members.insert(id.to_owned(), member);
        state.live.insert(id.to_owned());
    }
    state.disk = percents
        .iter()
        .map(|(node, percent)| ((*node).to_owned(), used(*percent)))
        .collect();
    let index = |name: &str| IndexShards {
        name: name.to_owned(),
        shards: 1,
        replicas: 1,
        delayed_ms: 0,
        ..IndexShards::default()
    };
    state.metadata = Metadata {
        files: BTreeMap::new(),
        indices: BTreeMap::from([
            ("u1".to_owned(), index("logs")),
            ("u2".to_owned(), index("metrics")),
        ]),
        disk: Thresholds::default(),
        filters: edgewit_cluster::state::filter::Filters::default(),
        awareness: edgewit_cluster::state::awareness::Awareness::default(),
    };
    let copies = |primary: &str, replicas: &[&str]| Copies {
        primary: Some(primary.to_owned()),
        term: 1,
        replicas: replicas.iter().map(|node| (*node).to_owned()).collect(),
        ..Copies::default()
    };
    state.allocation = BTreeMap::from([
        ("u1".to_owned(), vec![copies("a", &["b"])]),
        ("u2".to_owned(), vec![copies("c", &[])]),
    ]);
    state
}

#[rstest]
#[case::all_below(&[("a", 10), ("b", 10), ("c", 10)], &[], &[], &[])]
#[case::past_high_only(&[("a", 91), ("b", 10), ("c", 10)], &[], &[], &[])]
#[case::a_copy_flooded(&[("a", 10), ("b", 96), ("c", 10)], &[], &["logs"], &[])]
#[case::already_blocked(&[("a", 10), ("b", 96), ("c", 10)], &["u1"], &[], &[])]
#[case::freed(&[("a", 10), ("b", 10), ("c", 10)], &["u1"], &[], &["logs"])]
#[case::still_past_high(&[("a", 10), ("b", 91), ("c", 10)], &["u1"], &[], &[])]
#[case::a_node_unmeasured(&[("a", 10), ("c", 10)], &["u1"], &[], &[])]
fn indices_on_a_flooded_disk_are_blocked_and_released_below_high(
    #[case] percents: &[(&str, u64)],
    #[case] blocked: &[&str],
    #[case] block: &[&str],
    #[case] release: &[&str],
) {
    let blocked: BTreeSet<String> = blocked.iter().map(|uuid| (*uuid).to_owned()).collect();
    let (to_block, to_release) = changes(&state(percents), &blocked);
    assert_eq!(to_block, block);
    assert_eq!(to_release, release);
}

#[test]
fn nothing_changes_with_the_watermarks_off() {
    let mut state = state(&[("a", 99), ("b", 99), ("c", 99)]);
    state.metadata.disk.enabled = false;
    let (block, release) = changes(&state, &BTreeSet::from(["u2".to_owned()]));
    assert!(block.is_empty() && release.is_empty());
}
