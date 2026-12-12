use rstest::rstest;
use serde_json::{Value, json};

use super::*;
fn path_of(query: &Value) -> Option<String> {
    let node = crate::json_tree::parse(&query.to_string()).unwrap();
    let parsed = crate::search::query::parse(&node).unwrap();
    exists_path(&parsed).map(str::to_owned)
}

#[rstest]
#[case::exists(json!({"exists": {"field": "t", "boost": 2}}))]
#[case::one_must(json!({"bool": {"must": {"exists": {"field": "t"}}}}))]
#[case::one_should(json!({"bool": {"should": {"exists": {"field": "t"}}}}))]
#[case::same_filters(json!({"bool": {"filter": [{"exists": {"field": "t"}}, {"exists": {"field": "t"}}]}}))]
#[case::must_and_same_filter(json!({"bool": {"must": {"exists": {"field": "t"}}, "filter": {"exists": {"field": "t"}}}}))]
#[case::nested(json!({"bool": {"must": {"bool": {"filter": {"exists": {"field": "t"}}}}}}))]
fn exists_alone_is_counted_from_term_statistics(#[case] query: Value) {
    assert_eq!(path_of(&query).as_deref(), Some("t"));
}

#[rstest]
#[case::match_all(json!({"match_all": {}}))]
#[case::other_filter(json!({"bool": {"must": {"exists": {"field": "t"}}, "filter": {"term": {"k": "x"}}}}))]
#[case::two_shoulds(json!({"bool": {"should": [{"exists": {"field": "t"}}, {"exists": {"field": "t"}}]}}))]
#[case::two_fields(json!({"bool": {"filter": [{"exists": {"field": "t"}}, {"exists": {"field": "u"}}]}}))]
#[case::must_not(json!({"bool": {"must_not": {"exists": {"field": "t"}}}}))]
#[case::minimum_should_match(json!({"bool": {"should": {"exists": {"field": "t"}}, "minimum_should_match": 1}}))]
#[case::empty_bool(json!({"bool": {}}))]
fn other_queries_are_counted_hit_by_hit(#[case] query: Value) {
    assert_eq!(path_of(&query), None);
}
