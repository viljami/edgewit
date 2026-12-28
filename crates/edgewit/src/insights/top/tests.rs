use std::sync::Arc;

use rstest::rstest;

use super::{Limits, Metric, Record, Top};
use crate::insights::tests::record;

const LIMITS: Limits = Limits {
    enabled: true,
    size: 2,
    window: 60_000,
    groups: None,
};

/// With one group besides the top ones.
const GROUPS: Limits = Limits {
    groups: Some(1),
    ..LIMITS
};

/// Gives `top` a search of `group` that took `latency`, at `at`.
fn note_group(top: &mut Top, at: u64, group: &str, latency: u64) {
    top.turn(&GROUPS, at);
    assert!(top.takes(&GROUPS, Metric::Latency, 0));
    let mut record = record(latency, vec![]);
    record.group = Some(group.to_owned());
    top.put(Metric::Latency, Arc::new(record), GROUPS.size);
}

/// The groups that `top` shows, with what their searches took on average.
fn groups(top: &Top) -> Vec<(&str, u64)> {
    let shown = top.all(GROUPS.size);
    let shown = shown.map(|one| {
        let group = one.group.as_deref().unwrap_or_default();
        (group, one.value(Metric::Latency))
    });
    shown.collect()
}

/// Gives `top` a search that took `latency`, at `at`, as a node does.
fn note(top: &mut Top, limits: &Limits, at: u64, latency: u64) {
    top.turn(limits, at);
    if top.takes(limits, Metric::Latency, latency) {
        let record: Arc<Record> = Arc::new(record(latency, vec![]));
        top.put(Metric::Latency, record, limits.size);
    }
}

fn latencies(top: &Top) -> Vec<u64> {
    top.all(LIMITS.size)
        .map(|one| one.cost.of(Metric::Latency))
        .collect()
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
#[case::groups(GROUPS)]
fn other_settings_start_from_nothing(#[case] limits: Limits) {
    let mut top = Top::default();
    note(&mut top, &LIMITS, 60_000, 5);
    top.turn(&limits, 60_000);
    assert_eq!(latencies(&top), [0; 0]);
    assert_eq!(top.takes(&limits, Metric::Latency, 5), limits.enabled);
}

#[test]
fn similar_searches_count_together_and_groups_are_compared_by_their_average() {
    let mut top = Top::default();
    for (group, latency, shown) in [
        ("a", 9, vec![("a", 9)]),
        ("b", 5, vec![("a", 9), ("b", 5)]),
        ("c", 4, vec![("a", 9), ("b", 5)]),
        ("a", 0, vec![("b", 5), ("c", 4)]),
        ("c", 8, vec![("c", 6), ("b", 5)]),
    ] {
        note_group(&mut top, 60_000, group, latency);
        assert_eq!(groups(&top), shown);
    }
    let first = top.all(1).next().expect("a group").shown(false);
    let expected = serde_json::json!({"number": 12, "count": 2, "aggregationType": "AVERAGE"});
    assert_eq!(first["measurements"]["latency"], expected);
    assert_eq!(first["group_by"], "SIMILARITY");
    assert_eq!(first["query_group_hashcode"], "c");
    assert_eq!(top.sizes(2), (2, 3));
}

#[test]
fn a_new_group_needs_room() {
    let mut top = Top::default();
    for group in ["a", "b", "c"] {
        note_group(&mut top, 60_000, group, 1);
    }
    note_group(&mut top, 60_000, "e", 9);
    assert_eq!(groups(&top), [("a", 1), ("b", 1)]);
    note_group(&mut top, 60_000, "c", 9);
    assert_eq!(groups(&top), [("c", 5), ("a", 1)]);
    assert_eq!(top.sizes(2), (2, 3));
}

#[test]
fn only_the_top_groups_stay_for_one_more_window() {
    let mut top = Top::default();
    for (group, latency) in [("a", 1), ("b", 2), ("c", 3)] {
        note_group(&mut top, 60_000, group, latency);
    }
    top.turn(&GROUPS, 120_000);
    assert_eq!(groups(&top), [("c", 3), ("b", 2)]);
    assert_eq!(top.sizes(2), (0, 0));
}

#[test]
fn a_window_is_given_away_once_when_it_has_ended() {
    let mut top = Top::default();
    note(&mut top, &LIMITS, 60_000, 5);
    assert_eq!(top.ended().len(), 0);
    top.turn(&LIMITS, 120_000);
    assert_eq!(top.ended().len(), 1);
    assert_eq!(top.ended().len(), 0);
    assert_eq!(latencies(&top), [5]);
}
