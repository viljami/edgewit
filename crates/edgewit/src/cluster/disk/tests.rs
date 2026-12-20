use std::collections::BTreeMap;

use edgewit_cluster::{ClusterState, Member, state::disk::DiskUsage};
use rstest::rstest;

use super::{changed, runs_since, usage};

fn used(percent: u64) -> DiskUsage {
    DiskUsage {
        total: 10_000,
        free: 10_000 - percent * 100,
    }
}

fn state_with(disks: &[(&str, DiskUsage)]) -> ClusterState {
    ClusterState {
        disk: disks
            .iter()
            .map(|(node, disk)| ((*node).to_owned(), *disk))
            .collect(),
        ..ClusterState::default()
    }
}

#[rstest]
#[case::same(&[("a", used(50))], true)]
#[case::within_a_hundredth(&[("a", DiskUsage { total: 10_000, free: 4_950 })], true)]
#[case::past_a_hundredth(&[("a", DiskUsage { total: 10_000, free: 4_899 })], false)]
#[case::past_a_watermark(&[("a", used(86))], false)]
#[case::another_node(&[("b", used(50))], false)]
#[case::one_more_node(&[("a", used(50)), ("b", used(50))], false)]
fn disk_usage_is_recorded_only_when_it_changed_enough(
    #[case] measured: &[(&str, DiskUsage)],
    #[case] same: bool,
) {
    let state = state_with(&[("a", used(50))]);
    let measured: BTreeMap<String, DiskUsage> = measured
        .iter()
        .map(|(node, disk)| ((*node).to_owned(), *disk))
        .collect();
    assert_eq!(changed(&state, &measured), !same);
}

#[test]
fn a_crossed_watermark_is_recorded_even_by_a_small_step() {
    let state = state_with(&[(
        "a",
        DiskUsage {
            total: 10_000,
            free: 1_501,
        },
    )]);
    let measured = BTreeMap::from([(
        "a".to_owned(),
        DiskUsage {
            total: 10_000,
            free: 1_499,
        },
    )]);
    assert!(changed(&state, &measured));
}

#[rstest]
#[case::newer(&["3.15.0", "3.16.2"], true)]
#[case::one_older(&["3.15.0", "3.14.0"], false)]
#[case::next_major(&["4.0.0"], true)]
#[case::unknown(&[""], false)]
fn the_disk_monitor_waits_for_every_member_to_run_3_15(
    #[case] versions: &[&str],
    #[case] runs: bool,
) {
    let mut state = ClusterState::default();
    for (n, version) in versions.iter().enumerate() {
        let id = format!("n{n}");
        let member = Member {
            id: id.clone(),
            version: (*version).to_owned(),
            ..Member::default()
        };
        state.members.insert(id, member);
    }
    assert_eq!(runs_since(&state, (3, 15)), runs);
}

#[test]
fn a_data_dir_has_a_disk_with_some_room() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let disk = usage(dir.path()).expect("its disk");
    assert!(disk.total > 0 && disk.free <= disk.total, "{disk:?}");
}
