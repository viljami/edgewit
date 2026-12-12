use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{error::ErrorKind, json_tree};

fn parsed(text: &str) -> Result<Query, IndexError> {
    parse(&json_tree::parse(text).unwrap())
}

#[test]
fn term_shorthand_and_object_form_agree() {
    let short = parsed(r#"{"term": {"k": "a"}}"#).unwrap();
    let long = parsed(r#"{"term": {"k": {"value": "a", "boost": 2}}}"#).unwrap();
    assert_eq!(
        short,
        Query::Term {
            field: "k".into(),
            value: json!("a"),
            boost: 1.0
        }
    );
    assert_eq!(
        long,
        Query::Term {
            field: "k".into(),
            value: json!("a"),
            boost: 2.0
        }
    );
}

#[test]
fn bool_clauses_take_one_query_or_a_list() {
    let query = parsed(
        r#"{"bool": {"must": {"match_all": {}}, "filter": [{"exists": {"field": "n"}}, {"ids": {"values": ["1"]}}],
            "minimum_should_match": 1}}"#,
    )
    .unwrap();
    let Query::Bool(bool) = query else {
        panic!("not a bool query")
    };
    assert_eq!(bool.must.len(), 1);
    assert_eq!(bool.filter.len(), 2);
    assert_eq!(bool.minimum_should_match.as_deref(), Some("1"));
}

#[rstest]
#[case::unknown_query(r#"{"nope": {}}"#, ErrorKind::ParsingException, "unknown query [nope]", (1, 10))]
#[case::two_queries(r#"{"match_all": {}, "term": {"k": 1}}"#, ErrorKind::ParsingException, "[match_all] malformed query, expected [END_OBJECT] but found [FIELD_NAME]", (1, 19))]
#[case::term_option(r#"{"term": {"k": {"value": 1, "x": 2}}}"#, ErrorKind::ParsingException, "[term] query does not support [x]", (1, 34))]
#[case::no_field(r#"{"term": {}}"#, ErrorKind::IllegalArgumentException, "field name is null or empty", (0, 0))]
fn parse_errors_name_the_place(
    #[case] text: &str,
    #[case] kind: ErrorKind,
    #[case] reason: &str,
    #[case] at: (usize, usize),
) {
    let error = parsed(text).unwrap_err();
    assert_eq!((error.kind, error.reason.as_str()), (kind, reason));
    let position = error.position().map_or((0, 0), |pos| (pos.line, pos.col));
    assert_eq!(position, at);
}
