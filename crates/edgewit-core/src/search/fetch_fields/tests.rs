use serde_json::json;

use super::{FieldSpec, render};
use crate::mapping::Mappings;

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "@timestamp": {"type": "date"},
        "level": {"type": "keyword"},
        "ratio": {"type": "float"},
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
        &mappings(),
        SOURCE,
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
        &mappings(),
        SOURCE,
        &[],
        &[spec("level", None), spec("@timestamp", None)],
    )
    .unwrap();
    assert_eq!(shown["level"], json!(["error", "warn"]));
    assert_eq!(shown["@timestamp"], json!(["2023-11-14T22:13:20.123Z"]));
}

#[test]
fn docvalue_fields_refuse_text() {
    let err = render(&mappings(), SOURCE, &[], &[spec("message", None)]).unwrap_err();
    assert!(
        err.reason.contains("Text fields are not optimised"),
        "{}",
        err.reason
    );
}

#[test]
fn unmapped_or_missing_fields_are_left_out() {
    let shown = render(
        &mappings(),
        r#"{"level":"info"}"#,
        &[spec("nope", None), spec("ratio", None)],
        &[],
    )
    .unwrap();
    assert!(shown.is_empty());
}
