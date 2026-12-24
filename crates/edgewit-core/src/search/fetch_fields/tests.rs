use serde_json::json;

use super::{FieldSpec, render};
use crate::mapping::Mappings;

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "@timestamp": {"type": "date"},
        "level": {"type": "keyword"},
        "ratio": {"type": "float"},
        "half": {"type": "half_float"},
        "tenths": {"type": "scaled_float", "scaling_factor": 10},
        "message": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
    }}))
    .unwrap()
}

fn spec(field: &str, format: Option<&str>) -> FieldSpec {
    FieldSpec {
        field: field.to_owned(),
        format: format.map(str::to_owned),
    }
}

const SOURCE: &str = r#"{"@timestamp":1700000000123,"level":["warn","error","warn"],"ratio":1.1,"message":"disk full"}"#;

#[test]
fn fields_show_source_values_as_mapped() {
    let shown = render(
        (&mappings(), ""),
        ("1", SOURCE),
        &[
            spec("@timestamp", Some("strict_date_optional_time_nanos")),
            spec("message*", None),
            spec("ratio", None),
        ],
        &[],
    )
    .unwrap();
    assert_eq!(
        serde_json::Value::Object(shown),
        json!({
            "@timestamp": ["2023-11-14T22:13:20.123Z"],
            "message": ["disk full"],
            "message.raw": ["disk full"],
            "ratio": [1.1],
        })
    );
}

#[test]
fn docvalue_fields_sort_and_dedup_keywords() {
    let shown = render(
        (&mappings(), ""),
        ("1", SOURCE),
        &[],
        &[spec("level", None), spec("@timestamp", None)],
    )
    .unwrap();
    assert_eq!(shown["level"], json!(["error", "warn"]));
    assert_eq!(shown["@timestamp"], json!(["2023-11-14T22:13:20.123Z"]));
}

#[test]
fn docvalue_fields_refuse_text() {
    let err = render(
        (&mappings(), ""),
        ("1", SOURCE),
        &[],
        &[spec("message", None)],
    )
    .unwrap_err();
    assert!(
        err.reason.contains("Text fields are not optimised"),
        "{}",
        err.reason
    );
}

#[test]
fn unmapped_or_missing_fields_are_left_out() {
    let shown = render(
        (&mappings(), ""),
        ("1", r#"{"level":"info"}"#),
        &[spec("nope", None), spec("ratio", None)],
        &[],
    )
    .unwrap();
    assert!(shown.is_empty());
}

/// `fields` leaves out a field that skipped any of its values; its doc values have the others.
#[test]
fn a_field_that_skipped_a_value_is_left_out() {
    let mut mappings = mappings();
    mappings.skips.malformed = true;
    let source = r#"{"ratio":[1.5,"x"],"level":"warn"}"#;
    let show = |requested: &[FieldSpec], docvalue: &[FieldSpec]| {
        serde_json::Value::Object(
            render((&mappings, ""), ("1", source), requested, docvalue).unwrap(),
        )
    };

    assert_eq!(show(&[spec("*", None)], &[]), json!({"level": ["warn"]}));
    assert_eq!(show(&[], &[spec("ratio", None)]), json!({"ratio": [1.5]}));
    assert_eq!(
        show(&[spec("level", None)], &[spec("ratio", None)]),
        json!({"level": ["warn"], "ratio": [1.5]})
    );
}

/// `fields` shows the digits as they were written, doc values the number that is kept.
#[test]
fn decimals_show_in_two_ways() {
    let source = r#"{"half": 79.99, "tenths": 0.31}"#;
    let specs = [spec("half", None), spec("tenths", None)];

    let fields = render((&mappings(), ""), ("1", source), &specs, &[]).unwrap();
    let docvalues = render((&mappings(), ""), ("1", source), &[], &specs).unwrap();

    assert_eq!(
        serde_json::Value::Object(fields),
        json!({"half": [79.99], "tenths": [0.3]})
    );
    assert_eq!(
        serde_json::Value::Object(docvalues),
        json!({"half": [80.0], "tenths": [0.300_000_000_000_000_04]})
    );
}

#[test]
fn dates_show_in_the_locale_of_their_field() {
    let mappings = Mappings::parse(&json!({"properties": {
        "d": {"type": "date", "format": "d MMMM yyyy", "locale": "fr"},
        "n": {"type": "date_nanos", "locale": "de"},
    }}))
    .unwrap();
    let specs = [spec("d", None), spec("n", Some("EEEE d MMMM"))];
    let source = r#"{"d": "15 août 2024", "n": "2024-03-02"}"#;
    let shown = render((&mappings, ""), ("1", source), &specs, &[]).unwrap();
    assert_eq!(
        serde_json::Value::Object(shown),
        json!({"d": ["15 août 2024"], "n": ["Samstag 2 März"]})
    );
    let shown = render(
        (&mappings, ""),
        ("1", source),
        &[spec("d", Some("MMM"))],
        &[],
    )
    .unwrap();
    assert_eq!(shown["d"], json!(["août"]));
}
