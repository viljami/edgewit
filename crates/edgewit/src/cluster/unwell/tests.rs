use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

use edgewit_cluster::{ClusterState, Command, Member};

use super::{LIVENESS, Reports, next_manager};

fn member(raft_id: u64) -> Member {
    Member {
        id: format!("n{raft_id}"),
        name: format!("n{raft_id}"),
        raft_id,
        roles: vec!["cluster_manager".to_owned()],
        ..Member::default()
    }
}

#[test]
fn a_node_is_unwell_until_it_has_been_quiet() {
    let reports = Reports::default();
    assert!(!reports.names("n1"));
    assert!(reports.note("n1"), "the first time is news");
    assert!(!reports.note("n1"));
    assert!(reports.names("n1") && !reports.names("n2"));
    let before = Instant::now().checked_sub(LIVENESS).expect("a clock");
    *reports.0.lock().expect("the reports") = BTreeMap::from([("n1".to_owned(), before)]);
    assert!(!reports.names("n1"));
    assert!(reports.note("n1"), "news again");
}

#[test]
fn a_manager_hands_over_to_a_live_voter_that_is_well() {
    let mut state = ClusterState::default();
    for (at, id) in (1..).zip(1..=4) {
        state.apply(&Command::Join(member(id)), at);
    }
    let voting = BTreeSet::from([1, 2, 3]);
    let unwell = Reports::default();
    assert_eq!(next_manager(&state, "n1", &voting, &unwell), Some(2));
    unwell.note("n2");
    assert_eq!(next_manager(&state, "n1", &voting, &unwell), Some(3));
    let live = BTreeSet::from(["n1", "n2", "n4"].map(str::to_owned));
    state.apply(&Command::Live(live), 5);
    assert_eq!(
        next_manager(&state, "n1", &voting, &unwell),
        None,
        "n4 does not vote"
    );
}
