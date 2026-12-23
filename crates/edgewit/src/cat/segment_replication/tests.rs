use edgewit_cluster::Member;

use super::{COLUMNS, behind, cells};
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
    let units = [("bytes", "b"), ("time", "ms")].map(|(k, v)| (k.to_owned(), v.to_owned()));
    let cell = cells(&units);
    assert_eq!(
        COLUMNS.map(|column| cell("[logs][0]", &member, &lag, column)),
        ["[logs][0]", "n2", "10.0.0.2", "2", "3072", "40", "5", "0"]
    );
    assert!(behind(&lag));
    assert!(!behind(&Lag {
        last_ms: 5,
        ..Lag::default()
    }));
}
