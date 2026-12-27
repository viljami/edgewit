use std::sync::Arc;

use rstest::rstest;

use super::{Limits, Metric, Record, Top};
use crate::insights::tests::record;

const LIMITS: Limits = Limits {
    enabled: true,
    size: 2,
    window: 60_000,
};

/// Gives `top` a search that took `latency`, at `at`, as a node does.
fn note(top: &mut Top, limits: &Limits, at: u64, latency: u64) {
    top.turn(limits, at);
    if top.takes(limits, Metric::Latency, latency) {
        let record: Arc<Record> = Arc::new(record(latency, vec![]));
        top.put(Metric::Latency, record, limits.size);
    }
}

fn latencies(top: &Top) -> Vec<u64> {
    top.all().map(|one| one.cost.of(Metric::Latency)).collect()
}

#[test]
fn the_highest_of_a_window_are_kept() {
    let mut top = Top::default();
    for (latency, kept) in [
        (5, vec![5]),
        (7, vec![7, 5]),
        (5, vec![7, 5]),
        (6, vec![7, 6]),
    ] {
        note(&mut top, &LIMITS, 60_000, latency);
        assert_eq!(latencies(&top), kept);
    }
}

#[test]
fn an_equal_search_is_not_taken_once_enough_are_kept() {
    let mut top = Top::default();
    note(&mut top, &LIMITS, 0, 3);
    assert!(top.takes(&LIMITS, Metric::Latency, 3));
    note(&mut top, &LIMITS, 0, 3);
    assert!(!top.takes(&LIMITS, Metric::Latency, 3));
    assert!(top.takes(&LIMITS, Metric::Latency, 4));
}

#[rstest]
#[case::same_window(119_999, vec![5])]
#[case::next_window(120_000, vec![5])]
#[case::end_of_next_window(179_999, vec![5])]
#[case::window_after_that(180_000, vec![])]
fn a_window_stays_for_one_more(#[case] now: u64, #[case] kept: Vec<u64>) {
    let mut top = Top::default();
    note(&mut top, &LIMITS, 60_001, 5);
    top.turn(&LIMITS, now);
    assert_eq!(latencies(&top), kept);
}

#[test]
fn a_new_window_takes_any_search_and_shows_before_the_old_one() {
    let mut top = Top::default();
    note(&mut top, &LIMITS, 60_000, 8);
    note(&mut top, &LIMITS, 60_000, 9);
    note(&mut top, &LIMITS, 120_000, 1);
    assert_eq!(latencies(&top), [1, 9, 8]);
}

#[test]
fn a_clock_that_goes_back_changes_nothing() {
    let mut top = Top::default();
    note(&mut top, &LIMITS, 120_000, 5);
    top.turn(&LIMITS, 60_000);
    assert_eq!(latencies(&top), [5]);
}

#[rstest]
#[case::off(Limits { enabled: false, ..LIMITS })]
#[case::another_window(Limits { window: 300_000, ..LIMITS })]
fn other_settings_start_from_nothing(#[case] limits: Limits) {
    let mut top = Top::default();
    note(&mut top, &LIMITS, 60_000, 5);
    top.turn(&limits, 60_000);
    assert_eq!(latencies(&top), [0; 0]);
    assert_eq!(top.takes(&limits, Metric::Latency, 5), limits.enabled);
}
