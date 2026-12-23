use std::{collections::BTreeMap, time::Instant};

use edgewit_cluster::{ClusterState, state::Copies};

use super::{Lag, Lags};

/// A cluster whose only shard has its primary on `n1` and a replica on `n2`.
fn state() -> ClusterState {
    let copies = Copies {
        primary: Some("n1".to_owned()),
        replicas: ["n2".to_owned()].into(),
        ..Copies::default()
    };
    ClusterState {
        allocation: BTreeMap::from([("uuid".to_owned(), vec![copies])]),
        ..ClusterState::default()
    }
}

/// The checkpoints and bytes the only replica is behind.
fn behind(lags: &Lags) -> (u64, u64) {
    let listed = lags.list(&state(), "n2");
    let [
        Lag {
            checkpoints, bytes, ..
        },
    ] = listed.as_slice()
    else {
        panic!("one replica: {listed:?}");
    };
    (*checkpoints, *bytes)
}

#[test]
fn a_copy_catches_up_with_the_commits_before_it_asked() {
    let lags = Lags::default();
    lags.told("uuid", 0);
    lags.told("uuid", 0);
    let asked = Instant::now();
    lags.left("uuid", 0, 100);
    assert_eq!(behind(&lags), (2, 100));

    std::thread::sleep(std::time::Duration::from_millis(2));
    lags.told("uuid", 0);
    lags.caught_up("uuid", 0, asked);

    assert_eq!(behind(&lags), (1, 0), "told of one more while it copied");
    assert!(lags.list(&state(), "n2")[0].last_ms >= 2);
}

#[test]
fn a_copy_asked_for_as_the_commit_came_holds_it() {
    let lags = Lags::default();
    lags.told("uuid", 0);
    let told = lags.lock()[&("uuid".to_owned(), 0)].told[0];

    lags.caught_up("uuid", 0, told);

    assert_eq!(behind(&lags), (0, 0));
}

#[test]
fn a_copy_that_left_is_forgotten() {
    let lags = Lags::default();
    lags.told("uuid", 0);
    lags.told("deleted", 0);

    assert_eq!(lags.list(&state(), "n2").len(), 1);
    assert_eq!(lags.list(&state(), "n1"), []);
}
