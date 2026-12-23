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
#[case::negative_epoch(json!(-10))]
#[case::negative_year(json!(-1000))]
#[case::time_without_day(json!("2024-01T03:04"))]
#[case::comma(json!("2024-01-02T03:04:05,6"))]
#[case::zone_name(json!("2024-01-02T03:04:05Europe/Helsinki"))]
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
#[case("strict_date_time", json!("2024-01-02T03:04:05Z"), true)]
#[case("strict_date_time", json!("2024-01-02"), false)]
#[case("date_optional_time||epoch_second", json!("1700000000"), true)]
fn named_formats(#[case] format: &str, #[case] value: Value, #[case] accepted: bool) {
    assert_eq!(parses(format, &value), accepted, "{format} {value}");
}

#[rstest]
#[case(json!("2026-01-01T00:00:00Z"), 1_767_225_600_000)]
#[case(json!("2026-01-02"), 1_767_312_000_000)]
#[case(json!("2025-12-31T23:59:59.999Z"), 1_767_225_599_999)]
#[case(json!("2026-01-01T02:00:00+02:00"), 1_767_225_600_000)]
#[case(json!("1969-12-31"), -86_400_000)]
#[case(json!("2000-02-29T12"), 951_825_600_000)]
#[case(json!(1_767_312_000_000_i64), 1_767_312_000_000)]
#[case(json!("-10"), -10)]
#[case(json!("-1000"), -93_724_128_000_000)]
fn dates_become_epoch_millis(#[case] value: Value, #[case] expected: i64) {
    assert_eq!(super::millis(DEFAULT, &value), Some(expected), "{value}");
}

#[rstest]
#[case("2026", 1_767_311_999_999)]
#[case("2024-02", 1_706_831_999_999)]
#[case("2026-01-01", 1_767_311_999_999)]
#[case("2026-01-01T10", 1_767_265_199_999)]
#[case("2026-01-01T10:00:00.5", 1_767_261_600_500)]
fn partial_dates_fill_to_their_end(#[case] text: &str, #[case] expected: i64) {
    assert_eq!(
        super::parse(DEFAULT, text, super::Fill::End),
        Some(expected)
    );
}

#[rstest]
#[case("dd/MM/yyyy", "01/01/2026", Some(1_767_225_600_000))]
#[case("yyyy-MM-dd'T'HH:mm", "2026-01-01T01:30", Some(1_767_231_000_000))]
#[case("dd/MM/yyyy", "1/1/2026", None)]
#[case("dd/MM/yyyy", "31/02/2026", None)]
#[case("epoch_second", "1700000000.5", Some(1_700_000_000_500))]
fn patterns_and_epochs(#[case] format: &str, #[case] text: &str, #[case] expected: Option<i64>) {
    assert_eq!(super::parse(format, text, super::Fill::Start), expected);
}

// As OpenSearch 3.10.1 reads them.
#[rstest]
#[case::seconds("epoch_second", "5", 5000, 5999)]
#[case::seconds_with_a_fraction("epoch_second", "5.25", 5250, 5250)]
#[case::fraction_of_a_negative_second("epoch_second", "-1.5", -500, -500)]
#[case::ends_in_a_point("epoch_second", "5.", 5000, 5999)]
#[case::millis("epoch_millis", "5", 5, 5)]
#[case::negative_millis("epoch_millis", "-5", -5, -6)]
#[case::fraction_of_negative_millis("epoch_millis", "-1.5", -2, -2)]
#[case::micros(
    "epoch_micros",
    "1580718030123456",
    1_580_718_030_123,
    1_580_718_030_123
)]
fn epochs(#[case] format: &str, #[case] text: &str, #[case] start: i64, #[case] end: i64) {
    let read = |fill| super::parse(format, text, fill);
    assert_eq!(
        (read(super::Fill::Start), read(super::Fill::End)),
        (Some(start), Some(end))
    );
}

#[rstest]
#[case::too_many_places("epoch_millis", "5.1234567")]
#[case::places_of_a_micro("epoch_micros", "5.1234")]
#[case::no_digits("epoch_millis", ".5")]
#[case::words("epoch_second", "now")]
#[case::camel_case("epochMillis", "5")]
fn no_epochs(#[case] format: &str, #[case] text: &str) {
    assert_eq!(super::parse(format, text, super::Fill::Start), None);
}

#[test]
fn civil_dates_round_trip() {
    for days in [-800_000, -1, 0, 59, 10_956, 20_454, 2_000_000] {
        let (year, month, day) = super::civil_from_days(days);
        assert_eq!(super::days_from_civil(year, month, day), days);
    }
}
