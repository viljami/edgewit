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
#[case::an_unknown_and_another(r#"{"nope": {}, "term": {"k": 1}}"#, ErrorKind::ParsingException, "unknown query [nope]", (1, 10))]
#[case::no_query_first(r#"{"boost": 2, "term": {"k": 1}}"#, ErrorKind::ParsingException, "[boost] query malformed, no start_object after query name", (1, 11))]
#[case::term_option(r#"{"term": {"k": {"value": 1, "x": 2}}}"#, ErrorKind::ParsingException, "[term] query does not support [x]", (1, 34))]
#[case::exists_without_a_name(r#"{"exists": {"field": ""}}"#, ErrorKind::IllegalArgumentException, "field name is null or empty", (0, 0))]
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

#[rstest]
#[case::two(json!(2), Ok(2.0))]
#[case::text(json!(" 0.5 "), Ok(0.5))]
#[case::nothing(json!(0), Ok(0.0))]
#[case::minus_zero(json!(-0.0), Err("negative [boost] are not allowed in [exists], use a value between 0 and 1 to deboost"))]
#[case::below_zero(json!(-1), Err("negative [boost] are not allowed in [exists], use a value between 0 and 1 to deboost"))]
#[case::no_number(json!("x"), Err("For input string: \"x\""))]
fn boosts(#[case] value: Value, #[case] expected: Result<f32, &str>) {
    let found = parsed(&json!({"exists": {"field": "k", "boost": value}}).to_string());

    let expected = expected
        .map(|boost| Query::Exists {
            field: "k".into(),
            boost,
        })
        .map_err(str::to_owned);
    assert_eq!(found.map_err(|err| err.reason), expected);
}

/// These three are read by a parser that names the field.
#[rstest]
#[case::bool(r#"{"bool": {"boost": -1}}"#, ErrorKind::XContentParseException)]
#[case::ids(r#"{"ids": {"boost": -1}}"#, ErrorKind::ParsingException)]
#[case::match_all(r#"{"match_all": {"boost": -1}}"#, ErrorKind::ParsingException)]
fn a_boost_that_is_named(#[case] query: &str, #[case] kind: ErrorKind) {
    let err = parsed(query).unwrap_err();
    assert_eq!(err.kind, kind);
    assert!(
        err.reason.ends_with("failed to parse field [boost]"),
        "{}",
        err.reason
    );
}

#[rstest]
#[case::flat((2.0, 1.0, 2.0, 3.0), Some("top cannot be the same as bottom: 2.0 == 2.0"))]
#[case::thin((3.5, 2.0, 1.0, 2.0), Some("left cannot be the same as right: 2.0 == 2.0"))]
#[case::upside_down((1.0, 1.0, 2.5, 3.0), Some("top is below bottom corner: 1.0 vs. 2.5"))]
#[case::a_box((2.0, 1.0, 1.0, 3.0), None)]
#[case::around_the_antimeridian((2.0, 170.0, 1.0, -170.0), None)]
fn a_box_has_an_inside(#[case] sides: (f64, f64, f64, f64), #[case] expected: Option<&str>) {
    let (top, left, bottom, right) = sides;
    let sides = json!({"top": top, "left": left, "bottom": bottom, "right": right});
    let err = parsed(&json!({"geo_bounding_box": {"g": sides}}).to_string()).err();
    assert_eq!(err.map(|err| err.reason).as_deref(), expected);
}

/// The last weight counts; in a query string, a name without one keeps the weight from before.
#[rstest]
#[case(json!(["t^3", "e", "t^2"]), &[("e", 1.0), ("t", 2.0)])]
#[case(json!(["t^3", "e", "t"]), &[("e", 1.0), ("t", 3.0)])]
fn a_field_named_twice(#[case] fields: Value, #[case] expected: &[(&str, f32)]) {
    let query = json!({"query_string": {"query": "a", "fields": fields}}).to_string();
    let Query::QueryString(query) = parsed(&query).unwrap() else {
        panic!("no query string");
    };
    let found: Vec<(&str, f32)> = query
        .fields
        .iter()
        .map(|(name, weight)| (name.as_str(), *weight))
        .collect();
    assert_eq!(found, expected);
}
