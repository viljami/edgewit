use rstest::rstest;

use super::*;
use crate::{json_tree, search::request};

/// What is marked in an object: the words that the search looks for in objects at its path.
#[rstest]
#[case::none(json!({"match": {"t": "x"}}), 0)]
#[case::own(json!({"nested": {"path": "r", "query": {"match": {"r.w": "x"}}}}), 1)]
#[case::other(json!({"nested": {"path": "q", "query": {"match": {"q.w": "x"}}}}), 0)]
#[case::above(json!({"nested": {"path": "p", "query": {"nested": {"path": "r", "query": {"match_all": {}}}}}}), 1)]
#[case::bool(json!({"bool": {
    "must": [{"nested": {"path": "r", "query": {"match_all": {}}}}],
    "filter": [{"nested": {"path": "r", "query": {"match_all": {}}}}],
    "should": [{"nested": {"path": "r", "query": {"match_all": {}}}}],
    "must_not": [{"nested": {"path": "r", "query": {"match_all": {}}}}],
}}), 3)]
#[case::constant(json!({"constant_score": {"filter": {"nested": {"path": "r", "query": {"match_all": {}}}}}}), 1)]
#[case::best(json!({"dis_max": {"queries": [{"nested": {"path": "r", "query": {"match_all": {}}}}, {"match_all": {}}]}}), 1)]
#[case::function(json!({"function_score": {"query": {"nested": {"path": "r", "query": {"match_all": {}}}}, "weight": 2}}), 1)]
fn words_of_the_search_are_marked(#[case] query: Value, #[case] count: usize) {
    let body = json_tree::parse(&json!({"query": query}).to_string()).unwrap();
    let request = request::search(Some(&body), None, None).unwrap();
    let mut found = Vec::new();
    about(&request.query, "r", &mut found);
    assert_eq!(found.len(), count, "{found:?}");
}
