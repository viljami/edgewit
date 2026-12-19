//! `_analyze` bodies, parsed and refused as OpenSearch 3.10.1 does.

use rstest::rstest;
use serde_json::json;

use super::{Component, parse};

fn refused(body: &str, indexed: bool) -> (String, String) {
    let error = parse(body.as_bytes(), indexed).expect_err(body);
    (error.kind.as_str().to_owned(), error.reason)
}

#[test]
fn a_body_with_every_field_parses() {
    let request = parse(
        br#"{"text":["a",1],"tokenizer":"standard","filter":["lowercase",{"type":"stop"}],
            "explain":"true","attributes":"bytes","field":"f"}"#,
        false,
    )
    .expect("parses");
    assert_eq!(request.texts, ["a", "1"]);
    assert_eq!(request.tokenizer, Some(Component::Named("standard".into())));
    assert_eq!(
        request.filters[1],
        Component::Anonymous(
            json!({"type": "stop"})
                .as_object()
                .cloned()
                .unwrap_or_default()
        )
    );
    assert!(request.explain);
    assert_eq!(request.attributes, Some(vec!["bytes".to_owned()]));
    assert_eq!(request.field.as_deref(), Some("f"));
}

#[rstest]
#[case("", "parse_exception", "request body or source parameter is required")]
#[case(
    "[1]",
    "x_content_parse_exception",
    "[1:1] [analyze_request] Expected START_OBJECT but was: START_ARRAY"
)]
#[case(
    r#"{"text":"a","bogus":1}"#,
    "x_content_parse_exception",
    "[1:13] [analyze_request] unknown field [bogus]"
)]
#[case(
    r#"{"text":5}"#,
    "x_content_parse_exception",
    "[1:9] [analyze_request] text doesn't support values of type: VALUE_NUMBER"
)]
#[case(
    r#"{"text":"a","analyzer":5}"#,
    "x_content_parse_exception",
    "[1:24] [analyze_request] analyzer doesn't support values of type: VALUE_NUMBER"
)]
#[case(
    r#"{"text":"a","explain":"yes"}"#,
    "x_content_parse_exception",
    "[1:23] [analyze_request] failed to parse field [explain]"
)]
#[case(
    r#"{"text":[]}"#,
    "action_request_validation_exception",
    "Validation Failed: 1: text is missing;"
)]
#[case(
    r#"{"analyzer":"standard","tokenizer":"standard","text":"a"}"#,
    "action_request_validation_exception",
    "Validation Failed: 1: cannot define extra components on a named analyzer;"
)]
#[case(
    r#"{"analyzer":"standard","normalizer":"x","text":"a"}"#,
    "action_request_validation_exception",
    "Validation Failed: 1: index is required if normalizer is specified;2: tokenizer/analyze should be null if normalizer is specified;"
)]
fn bad_bodies_are_refused(#[case] body: &str, #[case] kind: &str, #[case] reason: &str) {
    assert_eq!(refused(body, false), (kind.to_owned(), reason.to_owned()));
}
