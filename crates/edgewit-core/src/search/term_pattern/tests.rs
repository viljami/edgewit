use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::error::ErrorKind;

fn pattern(kind: Kind, value: &str, case_insensitive: bool) -> Matcher {
    Matcher::new(&TermPattern {
        kind,
        field: "f".to_owned(),
        value: value.to_owned(),
        case_insensitive,
        boost: 1.0,
    })
    .unwrap()
}

#[rstest]
#[case::prefix(Kind::Prefix, "qu", false, "quick", true)]
#[case::prefix_is_whole(Kind::Prefix, "quick", false, "quick", true)]
#[case::prefix_case(Kind::Prefix, "QU", false, "quick", false)]
#[case::prefix_any_case(Kind::Prefix, "QU", true, "quick", true)]
#[case::empty_prefix(Kind::Prefix, "", false, "x", true)]
#[case::one_char(Kind::Wildcard, "f?x", false, "fox", true)]
#[case::one_char_needs_one(Kind::Wildcard, "f?x", false, "fx", false)]
#[case::any_run(Kind::Wildcard, "*o*", false, "dog", true)]
#[case::any_run_empty(Kind::Wildcard, "dog*", false, "dog", true)]
#[case::escaped(Kind::Wildcard, "f\\*", false, "f*", true)]
#[case::escaped_is_literal(Kind::Wildcard, "f\\*", false, "fox", false)]
#[case::whole_value(Kind::Wildcard, "o", false, "dog", false)]
#[case::unicode(Kind::Wildcard, "caf?", true, "CAFÉ", true)]
#[case::regexp(Kind::Regexp(lucene_regex::ALL), "f[aeiou]x", false, "fox", true)]
#[case::regexp_whole_term(Kind::Regexp(lucene_regex::ALL), "f[aeiou]", false, "fox", false)]
#[case::regexp_any_case(Kind::Regexp(lucene_regex::ALL), "FOX", true, "fox", true)]
fn patterns_match_terms(
    #[case] kind: Kind,
    #[case] value: &str,
    #[case] case_insensitive: bool,
    #[case] text: &str,
    #[case] expected: bool,
) {
    assert_eq!(
        pattern(kind, value, case_insensitive).matches(text),
        expected
    );
}

#[rstest]
#[case::prefix(Kind::Prefix, "qu", false, "qu")]
#[case::wildcard(Kind::Wildcard, "fo?x*", false, "fo")]
#[case::any_case(Kind::Wildcard, "fox", true, "")]
#[case::regexp(Kind::Regexp(lucene_regex::ALL), "fox.*", false, "")]
fn scans_start_at_the_literal_prefix(
    #[case] kind: Kind,
    #[case] value: &str,
    #[case] case_insensitive: bool,
    #[case] prefix: &str,
) {
    assert_eq!(
        pattern(kind, value, case_insensitive).literal_prefix(),
        prefix
    );
}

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

#[rstest]
#[case::suffix("*.gif HTTP/1.0", "GET /images/a.gif HTTP/1.0", true)]
#[case::suffix_miss("*.gif HTTP/1.0", "GET /images/a.gif HTTP/1.1", false)]
#[case::backtracks("*ab*abc", "xabyababc", true)]
#[case::backtracks_miss("*ab*abc", "xabyababd", false)]
#[case::stars_only("**", "", true)]
#[case::one_after_star("*?", "", false)]
#[case::multibyte("*é?", "caféx", true)]
fn wildcards_back_up_to_the_last_star(
    #[case] value: &str,
    #[case] text: &str,
    #[case] expected: bool,
) {
    assert_eq!(
        pattern(Kind::Wildcard, value, false).matches(text),
        expected
    );
}

#[rstest]
#[case::suffix("*.gif HTTP/1.0", Some(Shape::Suffix))]
#[case::contains("*images*", Some(Shape::Contains))]
#[case::exact("GET /", Some(Shape::Exact))]
#[case::stars("**", Some(Shape::Contains))]
#[case::glob("*.gif?", None)]
#[case::middle("GET*gif", None)]
fn simple_patterns_compare_bytes(#[case] value: &str, #[case] expected: Option<Shape>) {
    let matcher = pattern(Kind::Wildcard, value, false);
    assert_eq!(matcher.shape.as_ref().map(|(shape, _)| *shape), expected);
    for text in [
        "GET /images/a.gif HTTP/1.0",
        "GET /",
        "x.gif",
        "",
        "GET /english/gif",
    ] {
        assert_eq!(
            matcher.matches_bytes(text.as_bytes()),
            matcher.matches(text),
            "{value} on {text}"
        );
    }
}
