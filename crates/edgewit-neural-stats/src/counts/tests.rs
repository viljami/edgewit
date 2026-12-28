use rstest::rstest;

use super::*;
use crate::usage::{NEURAL, NEURAL_SPARSE};

fn told(counts: &Counts, usage: Usage, now: i64) -> [i64; 3] {
    let told = &counts.told(now)[usage.event];
    [
        "value",
        "trailing_interval_value",
        "minutes_since_last_event",
    ]
    .map(|number| told[number].as_i64().expect("a number"))
}

/// The five full minutes before the one that runs count as lately.
#[rstest]
#[case::same_minute(0, [2, 0, 0])]
#[case::next_minute(1, [2, 2, 1])]
#[case::fifth_minute(5, [2, 2, 5])]
#[case::sixth_minute(6, [2, 0, 6])]
fn an_event_is_lately_for_five_minutes(#[case] minutes: i64, #[case] expected: [i64; 3]) {
    let counts = Counts::default();
    let then = 100 * MINUTE;
    counts.add(&[NEURAL, NEURAL], then + 59_999);
    assert_eq!(told(&counts, NEURAL, then + minutes * MINUTE), expected);
    assert_eq!(
        told(&counts, NEURAL_SPARSE, then + minutes * MINUTE),
        [0, 0, 100 + minutes]
    );
}

#[test]
fn a_minute_takes_the_place_of_the_one_six_before() {
    let counts = Counts::default();
    for minute in 100..=106 {
        counts.add(&[NEURAL], minute * MINUTE);
    }
    assert_eq!(told(&counts, NEURAL, 106 * MINUTE), [7, 5, 0]);
    counts.clear();
    assert_eq!(told(&counts, NEURAL, 106 * MINUTE), [0, 0, 106]);
}

#[test]
fn a_node_tells_every_event_and_its_memory() {
    let told = Counts::default().told(0);
    assert_eq!(told.len(), EVENTS.len() + MEMORY.len());
    assert_eq!(
        told["memory.sparse.sparse_memory_usage"],
        json!({"value": 0.0, "stat_type": "memory"})
    );
}
