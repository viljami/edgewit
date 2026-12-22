use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::error::ErrorKind;

fn parsed(kind: Kind, body: &Value) -> Result<TermPattern, IndexError> {
    match parse(kind, &crate::json_tree::parse(&body.to_string()).unwrap())? {
        Query::TermPattern(parsed) => Ok(parsed),
        other => panic!("not a term pattern: {other:?}"),
    }
}

#[rstest]
#[case::short(Kind::Prefix, json!({"k": "qu"}), "qu")]
#[case::number(Kind::Prefix, json!({"k": 5}), "5")]
#[case::value(Kind::Wildcard, json!({"k": {"value": "f*", "rewrite": "constant_score"}}), "f*")]
#[case::wildcard_key(Kind::Wildcard, json!({"k": {"wildcard": "f*"}}), "f*")]
fn reads_the_value(#[case] kind: Kind, #[case] body: Value, #[case] value: &str) {
    let parsed = parsed(kind, &body).unwrap();
    assert_eq!((parsed.field.as_str(), parsed.value.as_str()), ("k", value));
}

#[rstest]
#[case::default(json!({"k": "f.*"}), lucene_regex::ALL)]
#[case::named(json!({"k": {"value": "f.*", "flags": "INTERVAL|anystring"}}), lucene_regex::INTERVAL | lucene_regex::ANYSTRING)]
#[case::value(json!({"k": {"value": "f.*", "flags_value": 1, "max_determinized_states": 100}}), lucene_regex::INTERSECTION)]
fn reads_regexp_flags(#[case] body: Value, #[case] flags: u32) {
    assert_eq!(
        parsed(Kind::Regexp(lucene_regex::ALL), &body).unwrap().kind,
        Kind::Regexp(flags)
    );
}

#[test]
fn reads_boost_and_case() {
    let parsed = parsed(
        Kind::Prefix,
        &json!({"k": {"value": "Q", "case_insensitive": true, "boost": 2}}),
    )
    .unwrap();
    assert!(parsed.case_insensitive);
    assert!((parsed.boost - 2.0).abs() < f32::EPSILON);
}

#[rstest]
#[case::no_value(Kind::Prefix, json!({"k": {"boost": 1}}), ErrorKind::IllegalArgumentException, "value cannot be null")]
#[case::unknown(Kind::Wildcard, json!({"k": {"value": "x", "bogus": 1}}), ErrorKind::ParsingException, "[wildcard] query does not support [bogus]")]
#[case::wildcard_key_on_prefix(Kind::Prefix, json!({"k": {"wildcard": "x"}}), ErrorKind::ParsingException, "[prefix] query does not support [wildcard]")]
#[case::scoring_rewrite(Kind::Prefix, json!({"k": {"value": "x", "rewrite": "top_terms_2"}}), ErrorKind::ParsingException, "[prefix] query rewrite [top_terms_2] is not supported by Edgewit")]
#[case::unknown_flag(Kind::Regexp(lucene_regex::ALL), json!({"k": {"value": "x", "flags": "BOGUS"}}), ErrorKind::IllegalArgumentException, "Unknown regexp flag [BOGUS]")]
#[case::flags_on_wildcard(Kind::Wildcard, json!({"k": {"value": "x", "flags": "ALL"}}), ErrorKind::ParsingException, "[wildcard] query does not support [flags]")]
#[case::two_fields(Kind::Prefix, json!({"k": "x", "l": "y"}), ErrorKind::ParsingException, "[prefix] query doesn't support multiple fields, found [k] and [l]")]
fn refused(
    #[case] kind: Kind,
    #[case] body: Value,
    #[case] error: ErrorKind,
    #[case] reason: &str,
) {
    let err = parsed(kind, &body).unwrap_err();
    assert_eq!(err.kind, error);
    assert_eq!(err.reason, reason);
}
