use base64::{Engine as _, engine::general_purpose::STANDARD};
use rstest::rstest;
use serde_json::{Value, json};

use super::MAX_DEPTH;
use crate::{
    error::IndexError,
    json_tree,
    search::{
        named::collecting,
        query::{self, Query},
    },
};

fn parse(query: &Value) -> Result<Query, IndexError> {
    query::parse(&json_tree::parse(&query.to_string()).unwrap())
}

fn wrapped(text: &str) -> Value {
    json!({"wrapper": {"query": STANDARD.encode(text)}})
}

fn refusal(query: &Value) -> (&'static str, String) {
    let error = parse(query).unwrap_err();
    (error.kind.as_str(), error.reason)
}

#[rstest]
#[case::alone("")]
#[case::before_other_text(" x")]
fn a_wrapped_query_is_the_query(#[case] rest: &str) {
    let query = json!({"term": {"a": {"value": "b", "boost": 2}}});
    let text = format!(" {query}{rest}");
    assert_eq!(parse(&wrapped(&text)).unwrap(), parse(&query).unwrap());
}

#[test]
fn names_in_a_wrapped_query_are_found() {
    let query = wrapped(r#"{"match_all": {"_name": "all"}}"#);
    let (_, found) = collecting(|| parse(&query));
    assert_eq!(found[0].name, "all");
}

#[test]
fn wrappers_in_each_other() {
    let nest = |times| {
        (0..times).fold(json!({"match_all": {}}), |query, _| {
            wrapped(&query.to_string())
        })
    };
    for _ in 0..2 {
        assert_eq!(parse(&nest(MAX_DEPTH)), parse(&nest(0)));
        let (_, reason) = refusal(&nest(MAX_DEPTH + 1));
        assert_eq!(reason, "[wrapper] more than 3 are inside each other");
    }
}

/// The deepest query that a request can hold does not use up the stack.
#[test]
fn deep_queries_in_each_other() {
    let nest = |inner: String| {
        let (open, close) = (r#"{"bool":{"must":"#, "}}");
        format!("{}{inner}{}", open.repeat(62), close.repeat(62))
    };
    let deepest = (0..MAX_DEPTH).fold(nest(r#"{"match_all":{}}"#.to_owned()), |query, _| {
        nest(wrapped(&query).to_string())
    });
    assert!(query::parse(&json_tree::parse(&deepest).unwrap()).is_ok());
}

#[rstest]
#[case::no_object(json!([]), "parsing_exception", "[wrapper] query malformed, no start_object after query name")]
#[case::empty(json!({}), "parsing_exception", "[wrapper] query malformed")]
#[case::other_name(json!({"other": "e30="}), "parsing_exception", "[wrapper] query malformed, expected `query` but was other")]
#[case::more(json!({"query": "e30=", "zzz": 1}), "parsing_exception",
    "[wrapper] malformed query, expected [END_OBJECT] but found [FIELD_NAME]")]
#[case::not_base64(json!({"query": "%"}), "json_parse_exception", "Illegal character '%' (code 0x25) in base64 content")]
#[case::no_text(json!({"query": ""}), "illegal_argument_exception", "query source text cannot be null or empty")]
#[case::list(json!({"query": "WzFd"}), "x_content_parse_exception", "Failed to derive xcontent")]
#[case::no_utf8(json!({"query": "abcd"}), "x_content_parse_exception", "Failed to derive xcontent")]
#[case::empty_object(json!({"query": "e30="}), "illegal_argument_exception", "query malformed, empty clause found at [1:2]")]
fn refusals(#[case] body: Value, #[case] kind: &str, #[case] reason: &str) {
    let refused = refusal(&json!({ "wrapper": body }));
    assert_eq!(refused, (kind, reason.to_owned()));
}

#[test]
fn a_wrapped_query_that_is_cut_off() {
    let (kind, _) = refusal(&wrapped("{"));
    assert_eq!(kind, "json_parse_exception");
}

#[rstest]
#[case::whole_number(json!(5), "VALUE_NUMBER_INT")]
#[case::number(json!(0.5), "VALUE_NUMBER_FLOAT")]
#[case::yes(json!(true), "VALUE_TRUE")]
#[case::no(json!(false), "VALUE_FALSE")]
#[case::null(json!(null), "VALUE_NULL")]
#[case::query(json!({"match_all": {}}), "START_OBJECT")]
fn values_that_are_no_text(#[case] value: Value, #[case] token: &str) {
    let refused = refusal(&json!({"wrapper": {"query": value}}));
    let reason = format!(
        "Current token ({token}) not VALUE_STRING or VALUE_EMBEDDED_OBJECT, cannot access as binary"
    );
    assert_eq!(refused, ("json_parse_exception", reason));
}
