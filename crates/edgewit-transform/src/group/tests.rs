use edgewit_core::mapping::Mappings;
use rstest::rstest;
use serde_json::{Value, json};

use super::Group;

/// 2026-01-01T00:00:00Z.
const NEW_YEAR: i64 = 1_767_225_600_000;
const HOUR: i64 = 3_600_000;

fn group(value: &Value) -> Group {
    Group::parse(value).unwrap()
}

#[rstest]
#[case(
    json!({"terms": {"source_field": "k"}}),
    json!({"terms": {"source_field": "k", "target_field": "k"}})
)]
#[case(
    json!({"histogram": {"source_field": "n", "target_field": "h", "interval": "5"}}),
    json!({"histogram": {"source_field": "n", "target_field": "h", "interval": 5.0}})
)]
#[case(
    json!({"date_histogram": {"source_field": "d", "fixed_interval": "1d"}}),
    json!({"date_histogram": {
        "fixed_interval": "1d", "source_field": "d", "target_field": "d", "timezone": "UTC", "format": null
    }})
)]
fn a_group_shows_what_it_was_not_told(#[case] value: Value, #[case] shown: Value) {
    assert_eq!(group(&value).render(), shown);
}

/// Checked on OpenSearch 3.10.1, but for the time zone, which it answers with a 500, and the intervals, which it does
/// not answer.
#[rstest]
#[case(json!({}), "Dimension cannot be null")]
#[case(json!({"foo": {}}), "Invalid dimension type [foo] found in dimensions")]
#[case(json!({"terms": {}}), "Source field cannot be null")]
#[case(json!({"histogram": {"interval": 1}}), "Source field must not be null")]
#[case(json!({"terms": {"source_field": ""}}), "Source and target field must not be empty")]
#[case(
    json!({"terms": {"source_field": "k", "target_field": ""}}),
    "Source and target field must not be empty"
)]
#[case(json!({"terms": {"source_field": "k", "foo": 1}}), "Invalid field [foo] found in terms dimension.")]
#[case(
    json!({"date_histogram": {"source_field": "d", "fixed_interval": "1d", "foo": 1}}),
    "Invalid field [foo] found in date histogram"
)]
#[case(json!({"histogram": {"source_field": "n"}}), "Interval field must not be null")]
#[case(
    json!({"histogram": {"source_field": "n", "interval": 0}}),
    "Interval must be a positive decimal"
)]
#[case(json!({"date_histogram": {"source_field": "d"}}), "Must specify a fixed or calendar interval")]
#[case(
    json!({"date_histogram": {"source_field": "d", "fixed_interval": "1d", "calendar_interval": "1d"}}),
    "Can only specify a fixed or calendar interval"
)]
#[case(
    json!({"date_histogram": {"source_field": "d", "fixed_interval": "1d", "timezone": "Nope"}}),
    "Unknown time-zone ID: Nope"
)]
#[case(
    json!({"date_histogram": {"source_field": "d", "fixed_interval": "x"}}),
    "The supplied interval [x] could not be parsed as a fixed interval."
)]
#[case(
    json!({"date_histogram": {"source_field": "d", "calendar_interval": "2d"}}),
    "The supplied interval [2d] could not be parsed as a calendar interval."
)]
fn a_group_that_cannot_be_used_is_refused(#[case] value: Value, #[case] reason: &str) {
    let refusal = Group::parse(&value).unwrap_err();
    assert_eq!((refusal.status, refusal.reason.as_str()), (400, reason));
}

#[rstest]
#[case(json!({"terms": {"source_field": "k"}}), &["keyword", "integer", "date", "boolean"])]
#[case(json!({"histogram": {"source_field": "k", "interval": 1}}), &["integer"])]
#[case(json!({"date_histogram": {"source_field": "k", "fixed_interval": "1d"}}), &["date"])]
fn a_group_fits_some_types(#[case] value: Value, #[case] fitting: &[&str]) {
    let group = group(&value);
    for name in ["keyword", "integer", "date", "boolean", "text"] {
        let body = json!({"properties": {"k": {"type": name}}});
        let mappings = Mappings::parse(&body).unwrap();
        let field = edgewit_core::fields::lookup(&mappings, "k").unwrap();
        assert_eq!(group.fits(field), fitting.contains(&name), "{name}");
    }
}

#[test]
fn a_composite_source_keeps_documents_without_the_field() {
    let calendar = json!({"date_histogram": {
        "source_field": "d", "target_field": "day", "calendar_interval": "day",
        "timezone": "Europe/Helsinki", "format": "yyyy"
    }});
    assert_eq!(
        group(&calendar).composite(),
        json!({"day": {"date_histogram": {
            "field": "d", "missing_bucket": true, "calendar_interval": "day", "time_zone": "Europe/Helsinki"
        }}})
    );
    let numbers = json!({"histogram": {"source_field": "n", "interval": 5}});
    assert_eq!(
        group(&numbers).composite(),
        json!({"n": {"histogram": {"field": "n", "missing_bucket": true, "interval": 5.0}}})
    );
}

#[rstest]
#[case(None, json!(NEW_YEAR), json!(NEW_YEAR))]
#[case(Some("yyyy-MM-dd HH"), json!(NEW_YEAR), json!("2026-01-01 02"))]
#[case(Some("yyyy"), json!(null), json!(null))]
fn a_date_is_shown_in_its_format_and_zone(
    #[case] format: Option<&str>,
    #[case] key: Value,
    #[case] shown: Value,
) {
    let dates = group(&json!({"date_histogram": {
        "source_field": "d", "calendar_interval": "day", "timezone": "Europe/Helsinki", "format": format
    }}));
    assert_eq!(dates.shown(&key), shown);
}

#[rstest]
#[case::values(json!({"terms": {"source_field": "k"}}), json!("a"), json!({"term": {"k": {"value": "a"}}}))]
#[case::numbers(json!({"terms": {"source_field": "k"}}), json!(7), json!({"term": {"k": {"value": 7}}}))]
#[case::histogram(
    json!({"histogram": {"source_field": "k", "interval": 5}}),
    json!(10.0),
    json!({"range": {"k": {"gte": 9.99995, "lte": 15.00005}}})
)]
#[case::fixed(
    json!({"date_histogram": {"source_field": "k", "fixed_interval": "90m"}}),
    json!(NEW_YEAR),
    json!({"range": {"k": {
        "gte": NEW_YEAR, "lt": NEW_YEAR + 90 * 60_000, "format": "epoch_millis"
    }}})
)]
#[case::milliseconds(
    json!({"date_histogram": {"source_field": "k", "fixed_interval": "20ms"}}),
    json!(NEW_YEAR),
    json!({"range": {"k": {"gte": NEW_YEAR, "lt": NEW_YEAR + 20, "format": "epoch_millis"}}})
)]
#[case::a_long_day(
    json!({"date_histogram": {"source_field": "k", "calendar_interval": "day"}}),
    json!(NEW_YEAR),
    json!({"range": {"k": {"gte": NEW_YEAR, "lt": NEW_YEAR + 25 * HOUR, "format": "epoch_millis"}}})
)]
fn a_query_finds_the_documents_of_a_bucket(
    #[case] value: Value,
    #[case] key: Value,
    #[case] clause: Value,
) {
    assert_eq!(group(&value).query(&key, false), ("filter", clause));
}

#[test]
fn a_time_among_the_values_of_a_date_is_a_range_of_one_millisecond() {
    let times = group(&json!({"terms": {"source_field": "d"}}));
    let range = json!({"gte": NEW_YEAR, "lt": NEW_YEAR + 1, "format": "epoch_millis"});
    assert_eq!(
        times.query(&json!(NEW_YEAR), true),
        ("filter", json!({"range": {"d": range}}))
    );
}

#[test]
fn a_missing_value_is_found_by_its_absence() {
    let values = group(&json!({"terms": {"source_field": "k", "target_field": "t"}}));
    assert_eq!(
        values.query(&Value::Null, false),
        ("must_not", json!({"exists": {"field": "k"}}))
    );
}

/// The longest that each unit gets, with the hour that a change of the clock adds.
#[rstest]
#[case("1m", 60_000)]
#[case("1h", HOUR)]
#[case("1w", 7 * 24 * HOUR + HOUR)]
#[case("month", 31 * 24 * HOUR + HOUR)]
#[case("1q", 92 * 24 * HOUR + HOUR)]
#[case("1y", 366 * 24 * HOUR + HOUR)]
fn a_calendar_range_is_as_long_as_it_can_be(#[case] interval: &str, #[case] length: i64) {
    let dates = json!({"date_histogram": {"source_field": "d", "calendar_interval": interval}});
    let (_, clause) = group(&dates).query(&json!(0), false);
    assert_eq!(clause["range"]["d"]["lt"], json!(length));
}
