use serde_json::{Value, json};

use super::*;

/// Bodies of `change_policy` with OpenSearch 3.10.1's answer: how many indices change, or the error.
/// The compat tests ask OpenSearch the same list again.
const REQUESTS: &str = include_str!("requests.json");

#[test]
fn a_request_is_read_as_listed() {
    let list: Vec<(String, Value)> = serde_json::from_str(REQUESTS).unwrap();
    let mut others = Vec::new();
    for (body, expected) in &list {
        let found = match Request::parse(body.as_bytes(), None) {
            Ok(_) => json!({"updated": 1}),
            Err(error) => crate::ism::parse::tests::told(&error),
        };
        if found != *expected {
            others.push(format!("{body}\n  {expected}\n  {found}"));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}

#[test]
fn a_retry_may_name_a_state() {
    let read =
        |body: &str| start_state(body.as_bytes()).map_err(|why| why.kind.as_str().to_owned());
    for (body, expected) in [
        ("", Ok(None)),
        ("{}", Ok(None)),
        (r#"{"state": null}"#, Ok(None)),
        (r#"{"x": 1, "state": "b"}"#, Ok(Some("b".to_owned()))),
        (r#"{"state": 1}"#, Err("parsing_exception".to_owned())),
        ("[]", Err("parsing_exception".to_owned())),
        ("{", Err("json_parse_exception".to_owned())),
    ] {
        assert_eq!(read(body), expected, "{body}");
    }
}
