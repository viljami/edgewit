use rstest::rstest;

use super::*;
use crate::aggs::{calendar, values::to_i64};

/// Values on both sides of bucket edges, before and after 1970.
const TIMES: [i64; 9] = [
    -7 * DAY - 1,
    -DAY,
    -1,
    0,
    1,
    HOUR - 1,
    HOUR,
    3 * DAY + 5,
    1_000_000_000_000,
];

#[rstest]
#[case::minute(Interval::Calendar(Calendar::Minute))]
#[case::hour(Interval::Calendar(Calendar::Hour))]
#[case::day(Interval::Calendar(Calendar::Day))]
#[case::week(Interval::Calendar(Calendar::Week))]
#[case::fixed(Interval::Fixed(90_000))]
fn equal_width_slots_match_calendar_keys(#[case] interval: Interval) {
    let (phase, width) = width(interval).unwrap();
    let rule = Rule::Width { phase, width };
    for a in TIMES {
        for b in TIMES {
            assert_eq!(
                rule.index(a) == rule.index(b),
                calendar::round(interval, a) == calendar::round(interval, b),
                "{a} and {b}"
            );
        }
    }
}

#[test]
fn months_have_no_equal_width_slots() {
    assert!(width(Interval::Calendar(Calendar::Month)).is_none());
    assert!(width(Interval::Calendar(Calendar::Year)).is_none());
}

#[test]
fn histogram_slots_match_histogram_keys() {
    let (interval, offset) = (2.5, 1.0);
    let rule = Rule::Histogram { interval, offset };
    let key = |x: i64| to_i64(((to_f64(x) - offset) / interval).floor());
    for x in -10..10 {
        assert_eq!(rule.index(x), key(x), "{x}");
    }
}

#[rstest]
#[case::identity(Rule::Identity)]
#[case::hours(Rule::Width { phase: 0, width: HOUR })]
#[case::weeks(Rule::Width { phase: -3 * DAY, width: 7 * DAY })]
fn a_span_holds_exactly_the_values_of_its_index(#[case] rule: Rule) {
    for x in TIMES {
        let (low, high) = rule.span(rule.index(x)).unwrap();
        assert!(low <= x && x <= high, "{x}");
        assert_eq!(rule.index(low), rule.index(x));
        assert_eq!(rule.index(high), rule.index(x));
        assert_ne!(rule.index(low - 1), rule.index(x));
        assert_ne!(rule.index(high + 1), rule.index(x));
    }
}
