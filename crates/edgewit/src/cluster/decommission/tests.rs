use std::collections::BTreeMap;

use edgewit_cluster::{Command, Member};

use super::*;
use crate::decommission::Status;

fn member(raft_id: u64, zone: &str, roles: &[&str]) -> Member {
    Member {
        id: format!("n{raft_id}"),
        name: format!("n{raft_id}"),
        raft_id,
        roles: roles.iter().map(|role| (*role).to_owned()).collect(),
        attributes: BTreeMap::from([("zone".to_owned(), zone.to_owned())]),
        ..Member::default()
    }
}

/// Three nodes that may be managers, in zones `a`, `b` and `c`, and a data node in `c`.
fn cluster() -> ClusterState {
    let mut state = ClusterState::default();
    let members = [
        member(1, "a", &["cluster_manager", "data"]),
        member(2, "b", &["cluster_manager", "data"]),
        member(3, "c", &["cluster_manager", "data"]),
        member(4, "c", &["data"]),
    ];
    for (at, member) in (1..).zip(members) {
        state.apply(&Command::Join(member), at);
    }
    state
}

fn voters(add: &[u64], remove: &[u64]) -> Voters {
    Voters {
        add: add.iter().copied().collect(),
        remove: remove.iter().copied().collect(),
    }
}

/// Zone `c` on its way out.
fn going() -> Decommission {
    Decommission {
        attribute: "zone".to_owned(),
        value: "c".to_owned(),
        status: Status::Init,
        request: String::new(),
        delay_ms: 0,
        until: 0,
    }
}

#[test]
fn a_manager_in_the_zone_hands_the_cluster_to_a_live_voter() {
    let mut state = cluster();
    let all = BTreeSet::from([1, 2, 3]);
    let next = |state: &ClusterState, local: u64, going: Option<&Decommission>| {
        let local = state.by_raft_id(local).expect("a member");
        next_manager(state, local, &all, going)
    };
    assert_eq!(next(&state, 3, Some(&going())), Some(1));
    assert_eq!(next(&state, 2, Some(&going())), None);
    assert_eq!(next(&state, 3, None), None);
    let live = ["n2", "n3", "n4"].map(str::to_owned);
    state.apply(&Command::Live(BTreeSet::from(live)), 8);
    assert_eq!(next(&state, 3, Some(&going())), Some(2));
}

#[test]
fn the_nodes_of_the_zone_stop_voting_and_vote_again_once_it_is_back() {
    let mut state = cluster();
    let going = going();
    let (all, left) = (BTreeSet::from([1, 2, 3]), BTreeSet::from([1, 2]));
    assert_eq!(Voters::of(&state, &all, Some(&going)), voters(&[], &[3]));
    assert_eq!(Voters::of(&state, &left, Some(&going)), voters(&[], &[]));
    assert_eq!(Voters::of(&state, &left, None), voters(&[3], &[]));
    assert_eq!(Voters::of(&state, &all, None), voters(&[], &[]));

    // Not one an operator excluded, nor one that is away.
    state.apply(&Command::Exclude(BTreeSet::from(["n3".to_owned()])), 8);
    assert_eq!(Voters::of(&state, &left, None), voters(&[], &[]));
    state.apply(&Command::Exclude(BTreeSet::new()), 9);
    let live = ["n1", "n2"].map(str::to_owned);
    state.apply(&Command::Live(BTreeSet::from(live)), 10);
    assert_eq!(Voters::of(&state, &left, None), voters(&[], &[]));
}
