use edgewit_cluster::{ClusterState, Member, state::disk::DiskUsage};
use rstest::rstest;

use super::change;

/// Data nodes with disks used to `percents`, as far as they were measured.
fn state(nodes: &[&str], percents: &[(&str, u64)]) -> ClusterState {
    let mut state = ClusterState::default();
    for id in nodes {
        let member = Member {
            id: (*id).to_owned(),
            roles: vec!["data".to_owned()],
            ..Member::default()
        };
        state.members.insert(member.id.clone(), member);
        state.live.insert((*id).to_owned());
    }
    let disks = percents.iter().map(|(node, percent)| {
        let usage = DiskUsage {
            total: 1000,
            free: 1000 - percent * 10,
        };
        ((*node).to_owned(), usage)
    });
    state.disk = disks.collect();
    state
}

#[rstest]
#[case::room(&[("a", 10), ("b", 10)], false, true, None)]
#[case::one_full(&[("a", 91), ("b", 10)], false, true, None)]
#[case::past_low_only(&[("a", 86), ("b", 86)], false, true, None)]
#[case::all_full(&[("a", 91), ("b", 96)], false, true, Some(true))]
#[case::still_full(&[("a", 91), ("b", 96)], true, true, None)]
#[case::one_has_room_again(&[("a", 89), ("b", 96)], true, true, Some(false))]
#[case::kept(&[("a", 89), ("b", 10)], true, false, None)]
#[case::not_measured(&[], true, true, None)]
fn the_block_follows_the_disks(
    #[case] percents: &[(&str, u64)],
    #[case] is_set: bool,
    #[case] is_released: bool,
    #[case] expected: Option<bool>,
) {
    let state = state(&["a", "b"], percents);
    assert_eq!(change(&state, is_set, is_released), expected);
}

#[test]
fn a_single_data_node_is_never_blocked() {
    let state = state(&["a"], &[("a", 99)]);
    assert_eq!(change(&state, false, true), None);
}
