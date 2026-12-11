use rstest::rstest;
use serde_json::{Value, json};

use super::parses;

const DEFAULT: &str = "strict_date_optional_time||epoch_millis";

#[rstest]
#[case::date(json!("2024-01-02"))]
#[case::year(json!("2024"))]
#[case::year_month(json!("2024-02"))]
#[case::leap_day(json!("2024-02-29"))]
#[case::hour(json!("2024-01-02T03"))]
#[case::minutes(json!("2024-01-02T03:04"))]
#[case::millis_utc(json!("2024-01-02T03:04:05.678Z"))]
#[case::nanos_offset(json!("2024-01-02T03:04:05.123456789+02:00"))]
#[case::compact_offset(json!("2024-01-02T03:04:05-0130"))]
#[case::hour_offset(json!("2024-01-02T03:04:05+05"))]
#[case::epoch_number(json!(1_700_000_000_000_i64))]
#[case::epoch_string(json!("1700000000000"))]
#[case::negative_epoch(json!(-1000))]
#[case::fractional_epoch(json!("1700000000000.5"))]
fn the_default_format_accepts(#[case] value: Value) {
    assert!(parses(DEFAULT, &value), "{value}");
}

#[rstest]
#[case::words(json!("not-a-date"))]
#[case::month_13(json!("2024-13-01"))]
#[case::feb_30(json!("2024-02-30"))]
#[case::not_leap(json!("2023-02-29"))]
#[case::short_year(json!("24-01-02"))]
#[case::hour_24(json!("2024-01-02T24:00"))]
#[case::time_without_day(json!("2024-01T03:04"))]
#[case::bad_zone(json!("2024-01-02T03:04:05X"))]
#[case::fraction_without_seconds(json!("2024-01-02T03:04.5"))]
#[case::empty(json!(""))]
#[case::boolean(json!(true))]
#[case::object(json!({"a": 1}))]
fn the_default_format_refuses(#[case] value: Value) {
    assert!(!parses(DEFAULT, &value), "{value}");
}

#[rstest]
#[case("epoch_millis", json!("2024-01-02"), false)]
#[case("epoch_second", json!(1_700_000_000), true)]
#[case("strict_date_time", json!("2024-01-02T03:04:05.678Z"), true)]
#[case("strict_date_time", json!("2024-01-02T03:04:05Z"), false)]
#[case("strict_date_time", json!("2024-01-02"), false)]
#[case("date_optional_time||epoch_second", json!("1700000000"), true)]
fn named_formats(#[case] format: &str, #[case] value: Value, #[case] accepted: bool) {
    assert_eq!(parses(format, &value), accepted, "{format} {value}");
}
