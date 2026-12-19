//! `date`.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::{refusal, run};

#[rstest]
#[case::iso(json!(["ISO8601"]), json!("2026-01-02T03:04:05Z"), None, None, "2026-01-02T03:04:05.000Z")]
#[case::iso_date(json!(["ISO8601"]), json!("2026-01-02"), None, None, "2026-01-02T00:00:00.000Z")]
#[case::iso_offset(json!(["ISO8601"]), json!("2026-01-02T03:04:05.123456+02:00"), None, None, "2026-01-02T01:04:05.123Z")]
#[case::iso_local_in_zone(json!(["ISO8601"]), json!("2026-01-02T03:04:05"), Some("+02:00"), None, "2026-01-02T03:04:05.000+02:00")]
#[case::unix(json!(["UNIX"]), json!("1700000000.5"), None, None, "2023-11-14T22:13:20.500Z")]
#[case::unix_number(json!(["UNIX"]), json!(1_700_000_000), None, None, "2023-11-14T22:13:20.000Z")]
#[case::unix_ms(json!(["UNIX_MS"]), json!(1_700_000_000_123_i64), None, None, "2023-11-14T22:13:20.123Z")]
#[case::tai64n(json!(["TAI64N"]), json!("4000000050d506482dbdf024"), None, None, "2012-12-22T01:00:46.767Z")]
#[case::apache(json!(["dd/MMM/yyyy:HH:mm:ss Z"]), json!("10/Oct/2000:13:55:36 -0700"), None, None, "2000-10-10T20:55:36.000Z")]
#[case::named_zone(json!(["yyyy-MM-dd HH:mm:ss"]), json!("2026-07-01 12:00:00"), Some("Europe/Helsinki"), None, "2026-07-01T12:00:00.000+03:00")]
#[case::output(json!(["yyyy-MM-dd"]), json!("2026-07-01"), None, Some("yyyy/MM/dd"), "2026/07/01")]
#[case::second_format(json!(["yyyy-MM-dd", "ISO8601"]), json!("2026-07-01T10:00:00Z"), None, None, "2026-07-01T10:00:00.000Z")]
#[case::optional_time(json!(["strict_date_optional_time"]), json!("2026-01-02T03:04"), None, None, "2026-01-02T03:04:00.000Z")]
fn dates_are_read_and_written_as_opensearch_does(
    #[case] formats: Value,
    #[case] value: Value,
    #[case] timezone: Option<&str>,
    #[case] output: Option<&str>,
    #[case] expected: &str,
) {
    let mut options = json!({"field": "a", "formats": formats});
    if let Some(timezone) = timezone {
        options["timezone"] = json!(timezone);
    }
    if let Some(output) = output {
        options["output_format"] = json!(output);
    }
    let out = run(&json!({"date": options}), &json!({"a": value.clone()}));
    assert_eq!(out, Ok(json!({"a": value, "@timestamp": expected})));
}

#[test]
fn a_date_no_format_reads_fails() {
    let out = run(
        &json!({"date": {"field": "a", "formats": ["yyyy-MM-dd", "ISO8601"]}}),
        &json!({"a": "nope"}),
    );
    assert_eq!(out, Err("unable to parse date [nope]".to_owned()));
}

#[test]
fn formats_must_be_a_list() {
    assert_eq!(
        refusal(&json!({"date": {"field": "a", "formats": "ISO8601"}})),
        "[formats] property isn't a list, but of type [java.lang.String]"
    );
    assert_eq!(
        refusal(&json!({"date": {"field": "a"}})),
        "[formats] required property is missing"
    );
}
