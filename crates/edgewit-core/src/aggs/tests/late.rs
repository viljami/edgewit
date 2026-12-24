//! Aggregations that stop at the `timeout` of their search.

use std::time::{Duration, Instant};

use serde_json::Value;

use super::{buckets::index_of, json};
use crate::{aggs::significant::background::each, stop};

/// 100 filters inside the 5,050 buckets of a matrix: the clock is read inside one block of documents.
#[test]
fn a_matrix_in_a_matrix_stops_at_its_timeout() {
    let index = index_of((0..2_000).map(|n| json!({"n": n})));
    let filters: Value = (0..100)
        .map(|n| (format!("f{n}"), json!({"range": {"n": {"gte": n}}})))
        .collect();
    let matrix = json!({"adjacency_matrix": {"filters": filters}});
    let mut outer = matrix.clone();
    outer["aggs"] = json!({"inner": matrix});
    let started = Instant::now();
    let timeout = Some(Duration::from_millis(300));
    let (_, stopped) = stop::within(timeout, || index.aggregate("visits", &json!({"m": outer})));
    assert!(stopped);
    let took = started.elapsed();
    assert!(took < Duration::from_secs(5), "it took {took:?}");
}

/// The background is counted once the search has run, in what is left to show its answer.
#[test]
fn counting_the_background_stops_with_the_search() {
    let index = index_of((0..5_000).map(|n| json!({"n": n})));
    let (_, shard) = index.engine.index_for("visits", "0").unwrap();
    let searcher = shard.searcher();
    let count = || {
        let mut count = 0;
        for segment in searcher.segment_readers() {
            each(segment, None, |_| count += 1).unwrap();
        }
        count
    };
    assert_eq!(count(), 5_000);

    let signal = stop::Signal::default();
    signal.stop();
    let segments = searcher.segment_readers().len();
    assert!(stop::listening(&signal, count) <= 1_024 * segments);
}
