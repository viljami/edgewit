use std::time::Duration;

use rstest::rstest;

use super::IndexSettings;

#[rstest]
#[case(None, Some(Duration::from_secs(1)))]
#[case(Some("-1"), None)]
#[case(Some("0"), Some(Duration::ZERO))]
#[case(Some("500ms"), Some(Duration::from_millis(500)))]
#[case(Some("30s"), Some(Duration::from_secs(30)))]
#[case(Some("2m"), Some(Duration::from_mins(2)))]
#[case(Some("1h"), Some(Duration::from_hours(1)))]
#[case(Some("1d"), Some(Duration::from_hours(24)))]
#[case(Some("10micros"), Some(Duration::from_micros(10)))]
#[case(Some("10nanos"), Some(Duration::from_nanos(10)))]
#[case(Some("5"), Some(Duration::from_secs(1)))]
#[case(Some("soon"), Some(Duration::from_secs(1)))]
fn refresh_every_reads_time_values(
    #[case] interval: Option<&str>,
    #[case] expected: Option<Duration>,
) {
    let settings = IndexSettings {
        refresh_interval: interval.map(str::to_owned),
        ..IndexSettings::default()
    };
    assert_eq!(settings.refresh_every(), expected);
}

fn parse(value: &serde_json::Value) -> Result<IndexSettings, crate::error::IndexError> {
    IndexSettings::parse(value)
}

#[rstest]
#[case::prefixed(serde_json::json!({"index.data.retention": "7"}), Some(7))]
#[case::nested(serde_json::json!({"index": {"data": {"retention": 7}}}), Some(7))]
#[case::plain(serde_json::json!({"data.retention": "3650"}), Some(3650))]
#[case::smallest(serde_json::json!({"data": {"retention": "1"}}), Some(1))]
#[case::null(serde_json::json!({"index.data.retention": null}), None)]
fn retention_is_a_whole_number_of_days(
    #[case] value: serde_json::Value,
    #[case] days: Option<u16>,
) {
    assert_eq!(parse(&value).unwrap().retention_days, days);
}

#[rstest]
#[case("0", "Data retention days must be between 1 and 3650")]
#[case("3651", "Data retention days must be between 1 and 3650")]
#[case("-3", "Data retention days must be between 1 and 3650")]
#[case("7d", "Data retention must be a valid integer representing days")]
#[case("1.5", "Data retention must be a valid integer representing days")]
#[case("", "Data retention must be a valid integer representing days")]
fn retention_out_of_range_or_not_an_integer_is_refused(#[case] value: &str, #[case] reason: &str) {
    let err = parse(&serde_json::json!({"index.data.retention": value})).unwrap_err();
    assert_eq!(err.kind, crate::error::ErrorKind::IllegalArgumentException);
    assert_eq!(err.reason, reason);
}

#[test]
fn timestamp_field_defaults_to_at_timestamp() {
    assert_eq!(IndexSettings::default().timestamp_field(), "@timestamp");
    let settings = parse(&serde_json::json!({"index": {"timestamp_field": "ts"}})).unwrap();
    assert_eq!(settings.timestamp_field.as_deref(), Some("ts"));
    assert_eq!(settings.timestamp_field(), "ts");
}

fn mappings(properties: &serde_json::Value) -> crate::mapping::Mappings {
    crate::mapping::Mappings::parse(&serde_json::json!({ "properties": properties })).unwrap()
}

#[rstest]
#[case::default_field(serde_json::json!({"data.retention": "7"}), serde_json::json!({"@timestamp": {"type": "date"}}))]
#[case::own_field(serde_json::json!({"data.retention": "7", "timestamp_field": "ts"}), serde_json::json!({"ts": {"type": "date", "format": "epoch_millis"}}))]
#[case::no_retention(serde_json::json!({"timestamp_field": "missing"}), serde_json::json!({}))]
fn the_timestamp_field_is_a_top_level_date_when_retention_is_set(
    #[case] settings: serde_json::Value,
    #[case] properties: serde_json::Value,
) {
    parse(&settings)
        .unwrap()
        .check_mappings(&mappings(&properties))
        .unwrap();
}

#[rstest]
#[case::unmapped(serde_json::json!({}))]
#[case::keyword(serde_json::json!({"@timestamp": {"type": "keyword"}}))]
#[case::nested(serde_json::json!({"a": {"properties": {"@timestamp": {"type": "date"}}}}))]
fn retention_without_a_top_level_date_field_is_refused(#[case] properties: serde_json::Value) {
    let err = parse(&serde_json::json!({"data.retention": "7"}))
        .unwrap()
        .check_mappings(&mappings(&properties))
        .unwrap_err();
    assert_eq!(err.kind, crate::error::ErrorKind::IllegalArgumentException);
    assert!(err.reason.contains("[@timestamp]"), "{}", err.reason);
}
