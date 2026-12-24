use rstest::rstest;
use serde_json::json;

use super::*;
use crate::aggs::{
    request::Calendar,
    tests::{cause, kind_of},
};

fn dates(more: &Value) -> Result<AggKind, IndexError> {
    let mut body = json!({"field": "at", "calendar_interval": "1q"});
    for (name, value) in more.as_object().unwrap() {
        body[name] = value.clone();
    }
    kind_of("date_histogram", &body)
}

fn numbers(hard: &Value) -> Result<AggKind, IndexError> {
    kind_of(
        "histogram",
        &json!({"field": "n", "interval": 5, "hard_bounds": hard}),
    )
}

#[rstest]
#[case::calendar(json!({}), Interval::Calendar(Calendar::Quarter))]
#[case::fixed(json!({"fixed_interval": "90m"}), Interval::Fixed(5_400_000))]
#[case::old_calendar(json!({"interval": "month"}), Interval::Calendar(Calendar::Month))]
#[case::old_fixed(json!({"interval": "2d"}), Interval::Fixed(172_800_000))]
#[case::old_milliseconds(json!({"interval": 250}), Interval::Fixed(250))]
fn intervals_parse(#[case] body: Value, #[case] expected: Interval) {
    assert!(
        matches!(dates(&body).unwrap(), AggKind::DateHistogram { interval: Some(interval), .. } if interval == expected)
    );
}

#[rstest]
#[case::later(json!("6h"), 21_600_000)]
#[case::with_a_sign(json!("+6h"), 21_600_000)]
#[case::earlier(json!("-1d"), -86_400_000)]
#[case::none(json!("0"), 0)]
#[case::number(json!(-5), -5)]
#[case::cut(json!(-1.9), -1)]
#[case::one_less_than_nothing(json!("+-1"), -1)]
fn offsets_parse(#[case] given: Value, #[case] expected: i64) {
    let kind = dates(&json!({"offset": given})).unwrap();
    assert!(matches!(kind, AggKind::DateHistogram { offset, .. } if offset == expected));
}

#[rstest]
#[case::empty("", "Index 0 out of bounds for length 0")]
#[case::unit(
    "-5",
    "failed to parse setting [DateHistogramAggregationBuilder.parseOffset] with value [5] as a time value: unit is \
     missing or unrecognized"
)]
fn offsets_need_a_unit(#[case] given: &str, #[case] why: &str) {
    assert_eq!(cause(dates(&json!({"offset": given}))), why);
}

#[rstest]
#[case::numbers(json!({"min": 1, "max": 2.5}), (json!(1.0), json!(2.5)))]
#[case::texts(json!({"min": "1", "max": "2.5"}), (json!(1.0), json!(2.5)))]
#[case::the_same(json!({"min": 1, "max": 1}), (json!(1.0), json!(1.0)))]
#[case::one(json!({"min": null, "max": 2}), (json!(null), json!(2.0)))]
fn bounds_of_numbers_parse(#[case] given: Value, #[case] (min, max): (Value, Value)) {
    let AggKind::Histogram { frame, .. } = numbers(&given).unwrap() else {
        panic!("no histogram")
    };
    assert_eq!(
        (frame.hard, frame.extended),
        (Some(Bounds { min, max }), None)
    );
}

#[rstest]
#[case::text(json!({"min": "x"}), "[1:61] [double_bounds] failed to parse field [min]")]
#[case::unknown(json!({"x": 1}), "[1:55] [double_bounds] unknown field [x]")]
#[case::past_each_other(json!({"max": 1, "min": 2}), "Failed to build [double_bounds] after last required field arrived")]
#[case::infinite(json!({"max": "Infinity"}), "Failed to build [double_bounds] after last required field arrived")]
fn other_bounds_are_refused(#[case] given: Value, #[case] why: &str) {
    assert_eq!(cause(numbers(&given)), why);
}

#[rstest]
#[case::whole(json!(5), true)]
#[case::whole_as_a_fraction(json!(5.0), true)]
#[case::text(json!("now-1d"), true)]
#[case::fraction(json!(5.5), false)]
fn bounds_of_dates_are_whole(#[case] min: Value, #[case] is_taken: bool) {
    assert_eq!(
        dates(&json!({"extended_bounds": {"min": min}})).is_ok(),
        is_taken
    );
}
