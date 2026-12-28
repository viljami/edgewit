use std::collections::BTreeMap;

use edgewit_cluster::{ClusterState, state::Copies};
use rstest::rstest;

use super::{PeerRecovery, Recoveries, settle};

#[rstest]
#[case::in_sync("n2", true)]
#[case::its_primary_now("n1", true)]
#[case::still_copied("n3", false)]
fn a_recovery_is_over_once_the_asking_nodes_state_says_so(
    #[case] target: &str,
    #[case] done: bool,
) {
    let copies = Copies {
        primary: Some("n1".to_owned()),
        replicas: ["n2", "n3"].map(str::to_owned).into(),
        in_sync: ["n2".to_owned()].into(),
        ..Copies::default()
    };
    let state = ClusterState {
        allocation: BTreeMap::from([("uuid".to_owned(), vec![copies])]),
        ..ClusterState::default()
    };
    let mut reported = [PeerRecovery {
        uuid: "uuid".to_owned(),
        shard: 0,
        source: "n1".to_owned(),
        target: target.to_owned(),
        catch_up: true,
        start_ms: 1,
        stop_ms: 2,
        ops: 2,
        bytes: 20,
        done: false,
    }];

    settle(&state, &mut reported);

    assert_eq!(reported[0].done, done);
}

#[test]
fn a_recovery_counts_what_its_parts_brought() {
    let recoveries = Recoveries::default();
    recoveries.start("uuid", 0, "n1", "n2", false);
    recoveries.add("uuid", 0, 2, 20);
    recoveries.add("uuid", 0, 1, 15);
    // Another shard has none.
    recoveries.add("uuid", 1, 5, 50);

    let kept = recoveries.lock();
    let counts: Vec<_> = kept.values().map(|one| (one.ops, one.bytes)).collect();
    assert_eq!(counts, [(3, 35)]);
}
