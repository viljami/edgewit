use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::error::ErrorKind;

fn parsed(body: &Value) -> Result<Query, IndexError> {
    match_query(&crate::json_tree::parse(&body.to_string()).unwrap())
}

fn parsed_match(body: &Value) -> Match {
    match parsed(body).unwrap() {
        Query::Match(parsed) => parsed,
        other => panic!("not a match query: {other:?}"),
    }
}

#[test]
fn short_form_takes_the_text() {
    let parsed = parsed_match(&json!({"body": "quick fox"}));
    assert_eq!(parsed.field, "body");
    assert_eq!(parsed.query, json!("quick fox"));
    assert_eq!(parsed.operator, Operator::Or);
    assert!(!parsed.zero_terms_all && !parsed.lenient);
    assert!((parsed.boost - 1.0).abs() < f32::EPSILON);
}

#[test]
fn long_form_reads_every_parameter() {
    let parsed = parsed_match(&json!({"body": {
        "query": 3, "operator": "AND", "minimum_should_match": "75%", "analyzer": "simple",
        "zero_terms_query": "ALL", "lenient": true, "boost": 2, "_name": "x", "max_expansions": 5
    }}));
    assert_eq!(parsed.query, json!(3));
    assert_eq!(parsed.operator, Operator::And);
    assert_eq!(parsed.minimum_should_match.as_deref(), Some("75%"));
    assert_eq!(parsed.analyzer.as_deref(), Some("simple"));
    assert!(parsed.zero_terms_all && parsed.lenient);
    assert!((parsed.boost - 2.0).abs() < f32::EPSILON);
}

#[rstest]
#[case::no_text(json!({"body": {"operator": "or"}}), ErrorKind::ParsingException, "No text specified for text query")]
#[case::operator(json!({"body": {"query": "x", "operator": "xor"}}), ErrorKind::IllegalArgumentException, "No enum constant org.opensearch.index.query.Operator.XOR")]
#[case::zero_terms(json!({"body": {"query": "x", "zero_terms_query": "some"}}), ErrorKind::ParsingException, "Unsupported zero_terms_query value [some]")]
#[case::fuzziness(json!({"body": {"query": "x", "fuzziness": "AUTO"}}), ErrorKind::ParsingException, "[match] query parameter [fuzziness] is not supported by Edgewit")]
#[case::two_fields(json!({"body": "x", "title": "y"}), ErrorKind::ParsingException, "[match] query doesn't support multiple fields, found [body] and [title]")]
fn refused(#[case] body: Value, #[case] kind: ErrorKind, #[case] reason: &str) {
    let err = parsed(&body).unwrap_err();
    assert_eq!(err.kind, kind);
    assert_eq!(err.reason, reason);
}

#[test]
fn two_fields_point_at_the_second_value() {
    let err = parsed(&json!({"body": "x", "title": "y"})).unwrap_err();
    let position = err
        .detail
        .and_then(|detail| detail.position)
        .expect("position");
    assert_eq!(position.col, 21);
}
