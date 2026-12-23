use edgewit_cluster::Member;

use super::{Cell, behind, cell};
use crate::cluster::segments::lag::Lag;

#[test]
fn a_replica_that_lags_shows_how_far_it_is_behind() {
    let member = Member {
        name: "n2".to_owned(),
        http: "10.0.0.2:9200".to_owned(),
        ..Member::default()
    };
    let lag = Lag {
        checkpoints: 2,
        bytes: 3 << 10,
        current_ms: 40,
        last_ms: 5,
        ..Lag::default()
    };
    for (column, expected) in [
        ("shardId", Cell::from("[logs][0]")),
        ("target_node", "n2".into()),
        ("target_host", "10.0.0.2".into()),
        ("checkpoints_behind", Cell::Number(2)),
        ("bytes_behind", Cell::Bytes(3 << 10)),
        ("current_lag", Cell::Millis(40)),
        ("last_completed_lag", Cell::Millis(5)),
        ("rejected_requests", Cell::Number(0)),
    ] {
        assert_eq!(cell("[logs][0]", &member, &lag, column), expected);
    }
    assert!(behind(&lag));
    assert!(!behind(&Lag {
        last_ms: 5,
        ..Lag::default()
    }));
}
