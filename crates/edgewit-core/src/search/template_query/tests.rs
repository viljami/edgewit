use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::{Value, json};

use super::{MAX_DEPTH, fill, is_in, is_part_of, unread};
use crate::{
    json_tree,
    search::query::{self, Query},
};

/// `search` with its places filled, or why they cannot be.
fn filled(search: Value) -> Result<Value, String> {
    let Value::Object(mut search) = search else {
        panic!("no body");
    };
    let kept = BTreeMap::from([
        ("x".to_owned(), json!("a")),
        ("list".to_owned(), json!(["a", {"b": 1}])),
        ("deep".to_owned(), json!("${x}")),
    ]);
    fill(&mut search, &kept).map_err(|error| error.reason)?;
    Ok(Value::Object(search))
}

#[rstest]
#[case::text(json!({"term": {"k": "${x}"}}), json!({"term": {"k": "a"}}))]
#[case::list(json!({"terms": {"k": "${list}"}}), json!({"terms": {"k": ["a", {"b": 1}]}}))]
#[case::in_a_list(json!({"terms": {"k": ["${x}", "b"]}}), json!({"terms": {"k": ["a", "b"]}}))]
#[case::name(json!({"term": {"${x}": "k"}}), json!({"term": {"a": "k"}}))]
#[case::once(json!({"term": {"k": "${deep}"}}), json!({"term": {"k": "${x}"}}))]
#[case::part_of_a_text(json!({"term": {"k": "b${x}"}}), json!({"term": {"k": "b${x}"}}))]
fn places_are_filled(#[case] template: Value, #[case] expected: Value) {
    let search = filled(json!({"query": {"template": template}}));
    assert_eq!(search, Ok(json!({"query": {"template": expected}})));
}

#[rstest]
#[case::unknown(json!({"term": {"k": "${y}"}}), "Variable not found: y")]
#[case::two(json!({"term": {"k": "${x} ${x}"}}), "Variable not found: x} ${x")]
#[case::open(json!({"term": {"k": "${x"}}), r#"Unclosed variable in template: "${x"}}"#)]
#[case::list_as_a_name(json!({"${list}": 1}), r#"Failed to rewrite template query: {"${list}":1}"#)]
fn places_without_a_value_are_refused(#[case] template: Value, #[case] why: &str) {
    let search = filled(json!({"query": {"template": template}}));
    assert_eq!(search, Err(why.to_owned()));
}

/// `T` stands for a template with a place.
#[rstest]
#[case::query(r#"{"query": T}"#, true)]
#[case::post_filter(r#"{"post_filter": T}"#, true)]
#[case::clauses(r#"{"query": {"bool": {"must": [{"match_all": {}}, T]}}}"#, true)]
#[case::aggregation(r#"{"aggs": {"a": {"filter": T}}}"#, true)]
#[case::named_filters(r#"{"aggs": {"a": {"filters": {"filters": {"b": T}}}}}"#, true)]
#[case::listed_filters(r#"{"aggs": {"a": {"filters": {"filters": [T]}}}}"#, true)]
#[case::name_of_an_aggregation(r#"{"aggs": T}"#, false)]
#[case::name_of_a_field(r#"{"query": {"term": T}}"#, false)]
#[case::param(r#"{"query": {"script": {"script": {"params": T}}}}"#, false)]
#[case::extension(r#"{"ext": T}"#, false)]
fn a_template_is_where_a_query_is(#[case] search: &str, #[case] is_one: bool) {
    let with = |value: &str| -> Value {
        let template = format!(r#"{{"template": {{"term": {{"k": "{value}"}}}}}}"#);
        serde_json::from_str(&search.replace('T', &template)).unwrap()
    };
    let expected = if is_one { with("a") } else { with("${x}") };

    assert_eq!(filled(with("${x}")), Ok(expected));
    assert_eq!(is_in(with("b").as_object().unwrap()), is_one);
}

#[test]
fn a_query_may_be_a_template_itself() {
    assert!(is_part_of(&json!({"template": {"match_all": {}}})));
    assert!(!is_part_of(&json!({"term": {"template": {"value": 1}}})));
}

fn parsed(query: &Value) -> Result<Query, crate::error::IndexError> {
    query::parse(&json_tree::parse(&query.to_string()).unwrap())
}

#[test]
fn a_template_is_the_query_in_it() {
    let inner = json!({"bool": {"filter": {"term": {"k": "a"}}}});
    assert_eq!(parsed(&json!({"template": inner})), parsed(&inner));
}

/// The error says where in the template it is, and shows it in the order of Java's map.
#[test]
fn the_cause_is_told() {
    let query = json!({"template": {"term": {}, "terms": {}}});
    let error = parsed(&query).unwrap_err();
    let cause = error.detail.unwrap().caused_by.unwrap();

    assert_eq!(
        error.reason,
        r#"Failed to rewrite template query: {"terms":{},"term":{}}"#
    );
    assert!(cause.reason.starts_with("[terms]"), "{}", cause.reason);
}

#[test]
fn templates_in_templates_have_a_limit() {
    let nested = |depth: usize| {
        let innermost = json!({"match_all": {}});
        (0..depth).fold(innermost, |query, _| json!({"template": query}))
    };
    assert!(parsed(&nested(MAX_DEPTH)).is_ok());
    let error = parsed(&nested(MAX_DEPTH + 1)).unwrap_err();
    assert!(error.reason.starts_with("Failed to rewrite template query"));
    // The next one is not among them.
    assert!(parsed(&nested(MAX_DEPTH)).is_ok());
}

#[test]
fn what_a_pipeline_may_still_fill_is_left_unread() {
    let query = json!({"template": {"terms": {"k": "${list}"}}});
    assert_eq!(unread(|| parsed(&query)), Ok(Query::MatchNone));
    assert!(parsed(&query).is_err());
    assert!(unread(|| parsed(&json!({"template": {}}))).is_err());
}
