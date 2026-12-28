use std::sync::Arc;

use super::{Finished, KEPT, RETENTION};
use crate::{cluster_settings::Store, insights::tests::record};

const IDLE: u64 = 5 * 60_000;

fn latencies(finished: &Finished, now: u64) -> Vec<u64> {
    let found = finished.follow(&Store::default(), now);
    let metric = super::super::record::Metric::Latency;
    found.iter().map(|record| record.cost.of(metric)).collect()
}

#[test]
fn searches_are_followed_from_the_first_time_that_they_are_asked_for() {
    let (finished, store) = (Finished::default(), Store::default());
    assert!(!finished.is_followed(&store, 1));
    assert_eq!(latencies(&finished, 1), [0_u64; 0]);
    assert!(finished.is_followed(&store, IDLE));
    finished.put(Arc::new(record(1, vec![])), 2);
    finished.put(Arc::new(record(2, vec![])), 3);
    assert_eq!(latencies(&finished, 10), [2, 1]);
    // Asked again at 10.
    assert!(finished.is_followed(&store, 9 + IDLE));
    assert!(!finished.is_followed(&store, 10 + IDLE));
    assert_eq!(latencies(&finished, 11 + IDLE), [0_u64; 0]);
}

#[test]
fn searches_that_nobody_followed_long_enough_are_forgotten_when_asked_for() {
    let finished = Finished::default();
    latencies(&finished, 0);
    finished.put(Arc::new(record(1, vec![])), 1);
    assert_eq!(latencies(&finished, IDLE), [0_u64; 0]);
}

#[test]
fn a_search_is_kept_for_five_minutes() {
    let finished = Finished::default();
    latencies(&finished, 0);
    finished.put(Arc::new(record(1, vec![])), 1);
    finished.put(Arc::new(record(2, vec![])), 2);
    latencies(&finished, 1000);
    assert_eq!(latencies(&finished, 1 + RETENTION), [2, 1]);
    assert_eq!(latencies(&finished, 2 + RETENTION), [2]);
}

#[test]
fn the_latest_are_kept() {
    let finished = Finished::default();
    latencies(&finished, 0);
    for latency in 0..=KEPT as u64 {
        finished.put(Arc::new(record(latency, vec![])), 1);
    }
    let kept = latencies(&finished, 2);
    assert_eq!(
        (kept.len(), kept[0], kept[KEPT - 1]),
        (KEPT, KEPT as u64, 1)
    );
}
