use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{
    catalog::IndexMeta,
    mapping::Mappings,
    search::source::SourceFilter,
    shard::{Outcome, Written},
};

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
#[case::script_and_doc(
    r#"{"script":"ctx._source.n++","doc":{"n":1}}"#,
    ErrorKind::ActionRequestValidationException,
    "Validation Failed: 1: can't provide both script and doc;"
)]
#[case::script_then_unknown_field(
    r#"{"script":"ctx._source.n = 1","unknown":1}"#,
    ErrorKind::XContentParseException,
    "[1:31] [UpdateRequest] unknown field [unknown]"
)]
#[case::a_list(
    "[1]",
    ErrorKind::XContentParseException,
    "[1:1] [UpdateRequest] Expected START_OBJECT but was: START_ARRAY"
)]
#[case::a_number(
    "1",
    ErrorKind::XContentParseException,
    "[1:1] [UpdateRequest] Expected START_OBJECT but was: VALUE_NUMBER"
)]
fn bad_requests(#[case] body: &str, #[case] kind: ErrorKind, #[case] reason: &str) {
    let error = UpdateRequest::parse(body).unwrap_err();
    assert_eq!((error.kind, error.reason.as_str()), (kind, reason));
}

#[test]
fn a_body_that_is_no_json_is_a_json_parse_error() {
    let error = UpdateRequest::parse("not json").unwrap_err();
    assert_eq!(error.kind, ErrorKind::JsonParseException);
}

/// The reason in a text that is no flag comes along.
#[rstest]
#[case::detect_noop(r#"{"doc":{},"detect_noop":"x"}"#)]
#[case::scripted(r#"{"doc":{},"scripted_upsert":"x"}"#)]
fn a_wrong_flag_has_a_cause(#[case] body: &str) {
    let error = UpdateRequest::parse(body).unwrap_err();
    let cause = error.detail.unwrap().caused_by.unwrap();
    assert_eq!(
        cause.reason,
        "Failed to parse value [x] as only [true] or [false] are allowed."
    );
}

#[test]
fn flags_accept_their_text() {
    let request = UpdateRequest::parse(
        r#"{"doc":{},"doc_as_upsert":"true","detect_noop":"false","scripted_upsert":true}"#,
    )
    .unwrap();
    assert!(request.doc_as_upsert);
    assert!(!request.detect_noop);
}

fn written(outcome: Outcome) -> Written {
    Written {
        outcome,
        version: 2,
        seq_no: 7,
        primary_term: 3,
        copies: 1,
    }
}

/// The `get` of an update of `{"title": "a", "n": 1}` with `body`, which is given `url`.
fn shown(body: &str, url: Option<&str>) -> Option<Value> {
    let source = url.map(|field| SourceFilter {
        includes: vec![field.to_owned()],
        ..SourceFilter::default()
    });
    let given = Given {
        source,
        ..Given::default()
    };
    let request = UpdateRequest::parse_with(body, given).unwrap();
    let seen = Seen::by(&request)?;
    let current = stored(r#"{"title":"a","n":1}"#);
    let meta = index();
    let change = request
        .change(&Rules::of(&meta), "1", Some(&current), "i", "u")
        .unwrap();
    seen.keep(&change, Some(&current));
    Some(seen.get(&written(Outcome::Updated)))
}

#[rstest]
#[case::nothing_asked(r#"{"doc":{"n":2}}"#, None, None)]
#[case::refused(r#"{"doc":{"n":2},"_source":false}"#, None, None)]
#[case::everything(r#"{"doc":{"n":2},"_source":true}"#, None, Some(json!({"title": "a", "n": 2})))]
#[case::a_noop(r#"{"doc":{"n":1},"_source":"n"}"#, None, Some(json!({"n": 1})))]
#[case::url(r#"{"doc":{"n":2}}"#, Some("n"), Some(json!({"n": 2})))]
#[case::body_before_url(r#"{"doc":{"n":2},"_source":"title"}"#, Some("n"), Some(json!({"title": "a"})))]
#[case::body_refuses(r#"{"doc":{"n":2},"_source":false}"#, Some("n"), None)]
fn an_update_shows_its_document(
    #[case] body: &str,
    #[case] url: Option<&str>,
    #[case] source: Option<Value>,
) {
    let expected = source
        .map(|source| json!({"_seq_no": 7, "_primary_term": 3, "found": true, "_source": source}));
    assert_eq!(shown(body, url), expected);
}

#[test]
fn the_first_document_is_kept() {
    let request = UpdateRequest::parse(r#"{"doc":{},"_source":true}"#).unwrap();
    let seen = Seen::by(&request).unwrap();
    for source in ["{\"n\":1}", "{\"n\":2}"] {
        seen.clone().keep(&Change::Index(source.to_owned()), None);
    }
    assert_eq!(
        seen.get(&written(Outcome::Created))["_source"],
        json!({"n": 1})
    );
}

/// The change of `body` to `{"n":1}` with pipelines that leave `left`, and what they got.
fn piped(body: &str, left: Option<Value>) -> (Result<Change, IndexError>, Option<Value>) {
    let mut got = None;
    let change = UpdateRequest::parse(body).unwrap().change_through(
        &Rules::of(&index()),
        ("a", Some(&stored(r#"{"n":1}"#))),
        ("i", "uuid"),
        |document| {
            got = Some(Value::Object(document));
            Ok(left.and_then(object))
        },
    );
    (change, got)
}

#[test]
fn only_what_pipelines_leave_is_checked_and_written() {
    let update = r#"{"doc": {"n": "none"}}"#;
    let (change, got) = piped(update, Some(json!({"title": "t"})));
    assert_eq!(change, Ok(indexed(&json!({"title": "t"}))));
    assert_eq!(got, Some(json!({"n": "none"})));

    let (refused, _) = piped(update, Some(json!({"n": "none"})));
    assert_eq!(refused.unwrap_err().kind, ErrorKind::MapperParsingException);
}

#[rstest]
#[case::dropped(r#"{"doc": {"n": 2}}"#, Some(json!({"n": 2})))]
#[case::nothing_new(r#"{"doc": {"n": 1}}"#, None)]
fn nothing_is_written_without_a_document(#[case] body: &str, #[case] asked: Option<Value>) {
    assert_eq!(piped(body, None), (Ok(Change::Noop), asked));
}

#[rstest]
#[case::doc(json!({"doc": {"n": 1}}), None)]
#[case::doc_as_upsert(json!({"doc": {"n": 1}, "doc_as_upsert": true}), Some(json!({"doc": {"title": "t"}, "doc_as_upsert": true})))]
#[case::upsert(
    json!({"doc": {"n": 1}, "upsert": {"n": 2}, "doc_as_upsert": true, "_source": true}),
    Some(json!({"doc": {"n": 1}, "upsert": {"title": "t"}, "doc_as_upsert": true, "_source": true}))
)]
fn what_an_update_inserts_can_be_replaced(#[case] body: Value, #[case] rewritten: Option<Value>) {
    let body = body.to_string();
    let mut request = UpdateRequest::parse(&body).unwrap();
    let Some(inserted) = request.inserted() else {
        assert_eq!(rewritten, None);
        return;
    };
    *inserted = object(json!({"title": "t"})).unwrap();
    let now = request.rewritten(body.as_bytes()).unwrap();
    assert_eq!(serde_json::from_str(&now).ok(), rewritten);
}

/// An update is decided again once the mappings have the fields that a script added.
#[test]
fn a_script_runs_once_for_a_version_of_a_document() {
    let body = r#"{"script":"ctx._source.n = (long)(Math.random() * 1000000000000L)"}"#;
    let request = UpdateRequest::parse(body).unwrap();
    let index = index();
    let decide = |current: &StoredDoc| {
        let change = request.change(&Rules::of(&index), "1", Some(current), "i", "uuid");
        change.unwrap()
    };
    let current = stored(r#"{"n":1}"#);
    let first = decide(&current);
    assert_eq!(decide(&current), first);
    let later = StoredDoc {
        seq_no: 1,
        ..current
    };
    assert_ne!(decide(&later), first);
}
