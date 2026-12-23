use rstest::rstest;
use serde_json::{Value, json};

use super::lone_clause;
use crate::{json_tree, search::query};

fn stands_for(body: &Value, scores: bool) -> query::Query {
    let node = json_tree::parse(&body.to_string()).unwrap();
    lone_clause(&query::parse(&node).unwrap(), scores).clone()
}

fn fox() -> Value {
    json!({"match": {"t": "fox"}})
}

#[rstest]
#[case::must(json!({"bool": {"must": [fox()]}}), true)]
#[case::should(json!({"bool": {"should": [fox()], "minimum_should_match": 1}}), true)]
#[case::nested(json!({"bool": {"must": [{"bool": {"should": [fox()]}}]}}), true)]
#[case::filter(json!({"bool": {"filter": [fox()]}}), false)]
#[case::boost_that_does_not_count(json!({"bool": {"must": [fox()], "boost": 2}}), false)]
fn one_clause_stands_for_the_bool(#[case] body: Value, #[case] scores: bool) {
    assert_eq!(stands_for(&body, scores), stands_for(&fox(), scores));
}

#[rstest]
#[case::two(json!({"bool": {"must": [fox(), fox()]}}))]
#[case::excludes(json!({"bool": {"must": [fox()], "must_not": [fox()]}}))]
#[case::filter_scores_nothing(json!({"bool": {"filter": [fox()]}}))]
#[case::boosted(json!({"bool": {"must": [fox()], "boost": 2}}))]
#[case::cannot_match(json!({"bool": {"should": [fox()], "minimum_should_match": 2}}))]
fn a_bool_stays(#[case] body: Value) {
    let node = json_tree::parse(&body.to_string()).unwrap();
    assert_eq!(stands_for(&body, true), query::parse(&node).unwrap());
}
