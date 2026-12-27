use rstest::rstest;
use serde_json::{Value, json};

use super::Dimension;
use crate::json_tree;

const HOUR: i64 = 3_600_000;

fn read(dimension: &Value) -> Dimension {
    Dimension::read(&json_tree::parse(&dimension.to_string()).unwrap()).unwrap()
}

/// A node from before release 25 reads the width; 0 for one that varies.
#[rstest]
#[case("fixed_interval", "90m", HOUR * 3 / 2)]
#[case("calendar_interval", "1m", 60_000)]
#[case("calendar_interval", "hour", HOUR)]
#[case("calendar_interval", "1d", 24 * HOUR)]
#[case("calendar_interval", "1w", 7 * 24 * HOUR)]
#[case("calendar_interval", "1M", 0)]
#[case("fixed_interval", "x", 0)]
fn the_width_of_dates_is_kept(#[case] kind: &str, #[case] interval: &str, #[case] millis: i64) {
    let dates = read(&json!({"date_histogram": {"source_field": "t", kind: interval}}));
    assert_eq!(dates.is_plain(), millis > 0);
    let Dimension::DateHistogram { interval_ms, .. } = dates else {
        panic!("not a date histogram")
    };
    assert_eq!(interval_ms, millis);
}

#[rstest]
#[case(json!({"date_histogram": {"source_field": "t", "fixed_interval": "1h", "target_field": "t2"}}), "t2.date_histogram", false)]
#[case(json!({"date_histogram": {"source_field": "t", "fixed_interval": "1h", "timezone": "Europe/Helsinki"}}), "t.date_histogram", false)]
#[case(json!({"date_histogram": {"source_field": "t", "fixed_interval": "1h", "timezone": "UTC"}}), "t.date_histogram", true)]
#[case(json!({"terms": {"source_field": "s", "target_field": "s"}}), "s.terms", true)]
#[case(json!({"terms": {"source_field": "s", "target_field": "s2"}}), "s2.terms", false)]
#[case(json!({"histogram": {"source_field": "n", "interval": 5}}), "n.histogram", true)]
#[case(json!({"histogram": {"source_field": "n", "interval": 5, "target_field": "n2"}}), "n2.histogram", false)]
fn a_dimension_has_a_field_in_the_target(
    #[case] given: Value,
    #[case] path: &str,
    #[case] is_plain: bool,
) {
    let dimension = read(&given);
    assert_eq!(
        (dimension.path().as_str(), dimension.is_plain()),
        (path, is_plain)
    );
}
