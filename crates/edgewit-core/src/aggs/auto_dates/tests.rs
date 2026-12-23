use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::aggs::tests::{cause, kind_of};

fn asked(options: &Value) -> Result<AutoDates, IndexError> {
    let mut body = json!({"field": "at"});
    let fields = body.as_object_mut().unwrap();
    fields.extend(options.as_object().unwrap().clone());
    match kind_of(NAME, &body)? {
        AggKind::AutoDates(asked) => Ok(asked),
        other => panic!("{other:?}"),
    }
}

#[rstest]
#[case::seconds("UTC", 0, "30s", 30_000)]
#[case::minutes("Z", 60_000, "5m", 6 * MINUTE)]
#[case::a_month("Z", 0, "1M", 31 * DAY)]
#[case::a_quarter("Z", 0, "3M", 90 * DAY)]
#[case::years("Z", 0, "5y", 1826 * DAY)]
#[case::the_day_clocks_go_back("Europe/Helsinki", 1_792_875_600_000, "1d", 1_792_875_600_000 + 25 * HOUR)]
fn a_bucket_ends_where_the_next_starts(
    #[case] zone: &str,
    #[case] start: i64,
    #[case] length: &str,
    #[case] end: i64,
) {
    let asked = asked(&json!({"time_zone": zone})).unwrap();
    assert_eq!(asked.end(start, length), Some(end));
}

#[rstest]
#[case::nothing("")]
#[case::no_count("d")]
#[case::another_unit("3w")]
#[case::another_letter("3ä")]
fn a_length_is_a_count_and_a_unit(#[case] length: &str) {
    assert_eq!(asked(&json!({})).unwrap().end(0, length), None);
}

/// As many as `search.max_buckets` has room for before the shortest buckets become the longest of their unit.
#[rstest]
#[case::from_seconds(json!({"buckets": 2184}), json!({"buckets": 2185}), 2184)]
#[case::from_hours(json!({"buckets": 5461, "minimum_interval": "hour"}), json!({"buckets": 5462, "minimum_interval": "hour"}), 5461)]
#[case::from_months(json!({"buckets": 21845, "minimum_interval": "month"}), json!({"buckets": 21846, "minimum_interval": "month"}), 21845)]
#[case::years(json!({"buckets": 65535, "minimum_interval": "year"}), json!({"buckets": 65536, "minimum_interval": "year"}), 65535)]
fn there_is_a_most(#[case] fits: Value, #[case] is_past: Value, #[case] most: usize) {
    asked(&fits).unwrap().check().unwrap();
    let refused = asked(&is_past).unwrap().check().unwrap_err();
    assert_eq!(refused.reason, format!("buckets must be less than {most}"));
}

#[rstest]
#[case::none(json!({"buckets": 0}), "buckets must be greater than 0 for [x]")]
#[case::fewer(json!({"buckets": -1}), "buckets must be greater than 0 for [x]")]
#[case::another_interval(json!({"minimum_interval": "week"}), "minimum_interval must be one of [[second, minute, hour, day, month, year]]")]
fn a_wrong_option_is_refused(#[case] options: Value, #[case] why: &str) {
    assert_eq!(cause(asked(&options).map(AggKind::AutoDates)), why);
}
