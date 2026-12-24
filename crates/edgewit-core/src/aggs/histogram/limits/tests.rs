use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{
    aggs::{plan, tests::agg},
    mapping::Mappings,
};

fn resolved(kind: &str, body: &Value) -> Result<[Span; 2], IndexError> {
    let mappings = json!({"properties": {
        "n": {"type": "long"}, "t": {"type": "date"}, "day": {"type": "date", "format": "dd.MM.yyyy"},
    }});
    let agg = agg(kind, body).unwrap();
    let plans = plan::resolve(&[agg], &Mappings::parse(&mappings).unwrap(), None)?;
    Ok([plans[0].extended, plans[0].hard])
}

fn span(min: Option<f64>, max: Option<f64>) -> Span {
    Span { min, max }
}

const JANUARY: f64 = 1_577_836_800_000.0;
const MARCH: f64 = 1_583_020_800_000.0;

#[rstest]
#[case::texts(json!({"field": "t", "hard_bounds": {"min": "2020-01-15", "max": "2020-03-02"}}))]
#[case::numbers(json!({"field": "t", "hard_bounds": {"min": 1_577_836_800_001_i64, "max": 1_583_020_800_000_i64}}))]
#[case::format_of_the_field(json!({"field": "day", "hard_bounds": {"min": "15.01.2020", "max": "01.03.2020"}}))]
#[case::own_format(json!({"field": "day", "format": "MM/yyyy", "hard_bounds": {"min": "01/2020", "max": "03/2020"}}))]
#[case::whatever_the_offset(json!({"field": "t", "offset": "10d", "hard_bounds": {"min": "2020-01-02", "max": "2020-03-02"}}))]
#[case::no_field(json!({"field": "none", "hard_bounds": {"min": "2020-01-15", "max": "2020-03-02"}}))]
fn bounds_of_dates_are_starts_of_intervals(#[case] mut body: Value) {
    body["calendar_interval"] = json!("month");
    let [extended, hard] = resolved("date_histogram", &body).unwrap();
    assert!(extended.is_open());
    assert_eq!(hard, span(Some(JANUARY), Some(MARCH)));
}

#[test]
fn bounds_of_numbers_stay_as_they_are() {
    let body = json!({"field": "n", "interval": 5, "hard_bounds": {"min": 2}, "extended_bounds": {"min": 2, "max": 7}});
    let spans = resolved("histogram", &body).unwrap();
    assert_eq!(spans, [span(Some(2.0), Some(7.0)), span(Some(2.0), None)]);
}

#[rstest]
#[case::past(
    json!({"extended_bounds": {"max": 7}, "hard_bounds": {"max": 6.5}}),
    "Extended bounds have to be inside hard bounds, hard bounds: [--6.5], extended bounds: [null--7.0]"
)]
#[case::before(
    json!({"extended_bounds": {"min": 1}, "hard_bounds": {"min": 2, "max": 5}}),
    "Extended bounds have to be inside hard bounds, hard bounds: [2.0--5.0], extended bounds: [1.0--null]"
)]
fn wider_extended_bounds_are_refused(#[case] mut body: Value, #[case] why: &str) {
    body["field"] = json!("n");
    body["interval"] = json!(1);
    assert_eq!(resolved("histogram", &body).unwrap_err().reason, why);
}

#[rstest]
#[case::one_day(json!({"min": 5, "max": 5}), None)]
#[case::past_each_other(
    json!({"min": 6, "max": 5}),
    Some("[hard_bounds.min][6] cannot be greater than [hard_bounds.max][5] for histogram aggregation [x]")
)]
fn bounds_of_dates_are_in_order(#[case] hard: Value, #[case] why: Option<&str>) {
    let body = json!({"field": "t", "calendar_interval": "day", "hard_bounds": hard});
    let refused = resolved("date_histogram", &body)
        .err()
        .map(|error| error.reason);
    assert_eq!(refused.as_deref(), why);
}

#[test]
fn bounds_of_dates_are_named_as_given() {
    let body = json!({
        "field": "t", "calendar_interval": "year",
        "extended_bounds": {"min": 5, "max": "2021"}, "hard_bounds": {"max": "2020"},
    });
    assert_eq!(
        resolved("date_histogram", &body).unwrap_err().reason,
        "Extended bounds have to be inside hard bounds, hard bounds: [--2020], extended bounds: [5--2021]"
    );
}

#[rstest]
#[case::inside(span(Some(2.0), Some(8.0)), [2.0, 8.0])]
#[case::around(span(Some(0.0), Some(10.0)), [1.0, 9.0])]
#[case::open(span(None, None), [1.0, 9.0])]
fn a_range_is_narrowed(#[case] limits: Span, #[case] expected: [f64; 2]) {
    let narrowed = limits.narrowed([1.0, 9.0], |bound| bound);
    assert_eq!(Vec::from(narrowed), expected);
}
