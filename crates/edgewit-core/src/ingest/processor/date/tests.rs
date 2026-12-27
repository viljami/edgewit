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
#[case::skipped_by_clocks(json!(["yyyy-MM-dd HH:mm:ss"]), json!("2026-03-29 03:30:00"), Some("Europe/Helsinki"), None, "2026-03-29T04:30:00.000+03:00")]
#[case::repeated_by_clocks(json!(["yyyy-MM-dd HH:mm:ss"]), json!("2026-10-25 01:30:00"), Some("Europe/London"), None, "2026-10-25T01:30:00.000+01:00")]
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

#[rstest]
#[case::none(None, "2 Feb 2024", Some("2024-02-02"))]
#[case::none_is_the_root(None, "2 February 2024", None)]
#[case::french(Some("fr-FR"), "2 février 2024", Some("2024-02-02"))]
#[case::its_own_names(Some("fr"), "2 Feb 2024", None)]
#[case::unknown(Some("zz"), "2 Feb 2024", None)]
#[case::template(Some("{{l}}"), "2 Februar 2024", Some("2024-02-02"))]
fn months_are_those_of_the_locale(
    #[case] locale: Option<&str>,
    #[case] text: &str,
    #[case] date: Option<&str>,
) {
    let mut options =
        json!({"field": "a", "formats": ["d MMMM yyyy"], "output_format": "yyyy-MM-dd"});
    if let Some(locale) = locale {
        options["locale"] = json!(locale);
    }
    let out = run(&json!({"date": options}), &json!({"a": text, "l": "de"}));
    let expected = match date {
        Some(date) => Ok(json!({"a": text, "l": "de", "@timestamp": date})),
        None => Err(format!("unable to parse date [{text}]")),
    };
    assert_eq!(out, expected);
}

/// The date keeps its offset in a zone, but for `ISO8601`, and the names it is written with are those of the root.
#[rstest]
#[case::no_zone("strict_date_time", None, "2024-02-02T22:00:00.123456Z Fri")]
#[case::zone(
    "strict_date_time",
    Some("Asia/Tokyo"),
    "2024-02-03T00:00:00.123456+02:00 Sat"
)]
#[case::iso("ISO8601", Some("Asia/Tokyo"), "2024-02-03T07:00:00.123456+09:00 Sat")]
#[case::iso_without_a_zone("ISO8601", None, "2024-02-02T22:00:00.123456Z Fri")]
fn offsets(#[case] format: &str, #[case] zone: Option<&str>, #[case] date: &str) {
    let mut options = json!({
        "field": "a",
        "formats": [format],
        "locale": "fr",
        "output_format": "yyyy-MM-dd'T'HH:mm:ss.SSSSSSXXX EEEE",
    });
    if let Some(zone) = zone {
        options["timezone"] = json!(zone);
    }
    let text = "2024-02-03T00:00:00.123456+02:00";
    let out = run(&json!({"date": options}), &json!({"a": text}));
    assert_eq!(out, Ok(json!({"a": text, "@timestamp": date})));
}

#[test]
fn a_date_without_a_year_is_one_of_this_year() {
    let read = |options: Value| {
        let out = run(&json!({"date": options}), &json!({"a": "Mar 3 04:05"})).unwrap();
        out["@timestamp"].as_str().unwrap().to_owned()
    };
    let options = json!({"field": "a", "formats": ["MMM d HH:mm"]});
    let this_year = jiff::Timestamp::now().strftime("%Y").to_string();
    assert_eq!(read(options), format!("{this_year}-03-03T04:05:00.000Z"));
}

#[rstest]
#[case("formats", json!({"field": "a", "formats": ["yyyy v"]}), "yyyy v")]
#[case("output_format", json!({"field": "a", "formats": ["yyyy"], "output_format": "J"}), "J")]
fn patterns_that_are_refused(#[case] option: &str, #[case] options: Value, #[case] pattern: &str) {
    assert_eq!(
        refusal(&json!({"date": options})),
        format!("[{option}] the date pattern [{pattern}] is not supported by Edgewit")
    );
}
