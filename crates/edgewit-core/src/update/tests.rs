use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{catalog::IndexMeta, mapping::Mappings};

fn index() -> IndexMeta {
    let mappings = Mappings::parse(&json!({
        "dynamic": "strict",
        "properties": {
            "title": {"type": "keyword"},
            "n": {"type": "long"},
            "meta": {"properties": {"a": {"type": "keyword"}, "b": {"type": "long"}}}
        }
    }))
    .unwrap();
    IndexMeta {
        mappings,
        ..IndexMeta::new("i").unwrap()
    }
}

fn stored(source: &str) -> StoredDoc {
    StoredDoc {
        source: source.to_owned(),
        version: 1,
        seq_no: 0,
        routing: None,
    }
}

fn change(body: &str, current: Option<&str>) -> Result<Change, IndexError> {
    let current = current.map(stored);
    UpdateRequest::parse(body).unwrap().change(
        &Rules::of(&index()),
        "1",
        current.as_ref(),
        "i",
        "uuid",
    )
}

fn indexed(source: &serde_json::Value) -> Change {
    Change::Index(source.to_string())
}

#[test]
fn doc_merges_objects_key_by_key() {
    let result = change(
        r#"{"doc":{"meta":{"b":2},"n":5}}"#,
        Some(r#"{"title":"a","meta":{"a":"x","b":1}}"#),
    );
    assert_eq!(
        result.unwrap(),
        indexed(&json!({"title": "a", "meta": {"a": "x", "b": 2}, "n": 5}))
    );
}

#[test]
fn null_and_scalars_replace_objects() {
    let result = change(
        r#"{"doc":{"meta":null,"title":null}}"#,
        Some(r#"{"title":"a","meta":{"a":"x"}}"#),
    );
    assert_eq!(
        result.unwrap(),
        indexed(&json!({"title": null, "meta": null}))
    );
}

#[test]
fn an_update_that_changes_nothing_is_a_noop_unless_detect_noop_is_false() {
    let current = Some(r#"{"meta":{"b":2}}"#);
    assert_eq!(
        change(r#"{"doc":{"meta":{"b":2}}}"#, current).unwrap(),
        Change::Noop
    );
    assert_eq!(
        change(r#"{"doc":{"meta":{"b":2}},"detect_noop":false}"#, current).unwrap(),
        indexed(&json!({"meta": {"b": 2}}))
    );
}

#[test]
fn a_missing_document_takes_the_upsert_or_the_doc_or_is_an_error() {
    assert_eq!(
        change(r#"{"doc":{"title":"d"},"upsert":{"title":"u"}}"#, None).unwrap(),
        indexed(&json!({"title": "u"}))
    );
    assert_eq!(
        change(r#"{"doc":{"title":"d"},"doc_as_upsert":true}"#, None).unwrap(),
        indexed(&json!({"title": "d"}))
    );
    let error = change(r#"{"doc":{"title":"d"}}"#, None).unwrap_err();
    assert_eq!(error.kind, ErrorKind::DocumentMissingException);
    assert_eq!(error.reason, "[1]: document missing");
    assert_eq!(error.index_uuid.as_deref(), Some("uuid"));
}

#[test]
fn the_stored_document_is_checked_against_the_mapping() {
    let error = change(r#"{"doc":{"extra":1}}"#, Some("{}")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::StrictDynamicMappingException);
    let error = change(r#"{"doc":{"n":"abc"}}"#, Some("{}")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::MapperParsingException);
    let error = change(r#"{"doc":{"title":"x"},"upsert":{"extra":1}}"#, None).unwrap_err();
    assert_eq!(error.kind, ErrorKind::StrictDynamicMappingException);
    // The upsert is only checked when it is used.
    change(r#"{"upsert":{"extra":1},"doc":{"title":"x"}}"#, Some("{}")).unwrap();
}

#[rstest]
#[case::empty("", ErrorKind::ParseException, "request body is required")]
#[case::no_doc(
    "{}",
    ErrorKind::ActionRequestValidationException,
    "Validation Failed: 1: script or doc is missing;"
)]
#[case::upsert_only(
    r#"{"upsert":{"title":"u"}}"#,
    ErrorKind::ActionRequestValidationException,
    "Validation Failed: 1: script or doc is missing;"
)]
#[case::unknown(
    r#"{"doc":{"title":"x"},"unknown":1}"#,
    ErrorKind::XContentParseException,
    "[1:22] [UpdateRequest] unknown field [unknown]"
)]
#[case::doc_number(
    r#"{"doc":1}"#,
    ErrorKind::XContentParseException,
    "[1:8] [UpdateRequest] doc doesn't support values of type: VALUE_NUMBER"
)]
#[case::detect_noop_word(
    r#"{"doc":{"title":"x"},"detect_noop":"maybe"}"#,
    ErrorKind::XContentParseException,
    "[1:36] [UpdateRequest] failed to parse field [detect_noop]"
)]
#[case::multi_line(
    "{\n  \"doc\": {},\n  \"nope\": true\n}",
    ErrorKind::XContentParseException,
    "[3:3] [UpdateRequest] unknown field [nope]"
)]
#[case::script(
    r#"{"script":"ctx._source.n++"}"#,
    ErrorKind::IllegalArgumentException,
    "Edgewit does not support scripts: update with [doc] instead of [script]"
)]
#[case::script_then_unknown_field(
    r#"{"script":"ctx._source.n = 1","unknown":1}"#,
    ErrorKind::XContentParseException,
    "[1:31] [UpdateRequest] unknown field [unknown]"
)]
fn bad_requests(#[case] body: &str, #[case] kind: ErrorKind, #[case] reason: &str) {
    let error = UpdateRequest::parse(body).unwrap_err();
    assert_eq!((error.kind, error.reason.as_str()), (kind, reason));
}

#[rstest]
#[case::not_json("not json")]
#[case::array("[1]")]
fn a_body_that_is_not_an_object_is_a_json_parse_error(#[case] body: &str) {
    assert_eq!(
        UpdateRequest::parse(body).unwrap_err().kind,
        ErrorKind::JsonParseException
    );
}

#[test]
fn flags_accept_their_text() {
    let request =
        UpdateRequest::parse(r#"{"doc":{},"doc_as_upsert":"true","detect_noop":"false"}"#).unwrap();
    assert!(request.doc_as_upsert);
    assert!(!request.detect_noop);
}
