use std::collections::BTreeSet;

use edgewit_cluster::{ClusterState, Command, Member};
use rstest::rstest;

use super::stays;

/// `members` nodes, of which `live` are here.
fn cluster(members: u64, live: &[u64]) -> ClusterState {
    let mut state = ClusterState::default();
    for raft_id in 1..=members {
        let member = Member {
            id: format!("n{raft_id}"),
            raft_id,
            ..Member::default()
        };
        state.apply(&Command::Join(member), raft_id);
    }
    let live = live.iter().map(|raft_id| format!("n{raft_id}")).collect();
    state.apply(&Command::Live(live), members + 1);
    state
}

#[rstest]
#[case::all_are_here(&[1, 2, 3], &[1, 2, 3], &[1], true)]
#[case::one_of_the_two_left_is_away(&[1, 3], &[1, 2, 3], &[1], false)]
#[case::the_one_that_is_away_goes(&[1, 3], &[1, 2, 3], &[2], true)]
#[case::two_of_the_three_left_are_here(&[1, 2, 3], &[1, 2, 3, 4], &[1], true)]
#[case::nobody_is_left(&[1, 2, 3], &[1, 2, 3], &[1, 2, 3], false)]
#[case::one_that_is_here_does_not_vote(&[1, 3, 4], &[1, 2, 3], &[1], false)]
fn most_of_the_voters_left_have_to_be_here(
    #[case] live: &[u64],
    #[case] voting: &[u64],
    #[case] going: &[u64],
    #[case] expected: bool,
) {
    let ids = |ids: &[u64]| ids.iter().copied().collect::<BTreeSet<u64>>();
    let state = cluster(4, live);
    assert_eq!(stays(&state, &ids(voting), &ids(going)), expected);
}
