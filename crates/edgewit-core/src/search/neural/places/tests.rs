//! Where `neural` queries are found.

use rstest::rstest;
use serde_json::json;

use super::*;

/// The fields of the `neural` queries in `body`, in the order in which they are found.
fn found(mut body: Value) -> Vec<String> {
    let mut found = Vec::new();
    each(&mut body, &mut |query| {
        let fields = query[NAME].as_object().unwrap();
        found.push(fields.keys().next().unwrap().clone());
    });
    found
}

fn on(field: &str) -> Value {
    json!({"neural": {field: {}}})
}

#[rstest]
#[case::alone(on("a"), &["a"])]
#[case::must(json!({"bool": {"must": [on("a"), {"term": {"x": 1}}, on("b")], "should": on("c")}}), &["a", "b", "c"])]
#[case::filter(json!({"bool": {"filter": [on("a")], "must_not": [on("b")]}}), &["a", "b"])]
#[case::boosting(json!({"boosting": {"positive": on("a"), "negative": on("b")}}), &["a", "b"])]
#[case::constant_score(json!({"constant_score": {"filter": on("a")}}), &["a"])]
#[case::dis_max(json!({"dis_max": {"queries": [on("a"), on("b")]}}), &["a", "b"])]
#[case::hybrid(json!({"hybrid": {"queries": [on("a"), on("b")], "filter": on("c")}}), &["a", "b", "c"])]
#[case::nested(json!({"nested": {"path": "p", "query": on("a")}}), &["a"])]
#[case::has_child(json!({"has_child": {"type": "t", "query": on("a")}}), &["a"])]
#[case::has_parent(json!({"has_parent": {"parent_type": "t", "query": on("a")}}), &["a"])]
#[case::script_score(json!({"script_score": {"query": on("a")}}), &["a"])]
#[case::functions(json!({"function_score": {"query": on("a"), "functions": [{"weight": 1}, {"filter": on("b")}]}}), &["a", "b"])]
#[case::filter_of_knn(json!({"knn": {"v": {"filter": on("a")}}}), &["a"])]
#[case::filter_of_neural(json!({"neural": {"a": {"filter": {"bool": {"must": on("b")}}}}}), &["b", "a"])]
#[case::field_with_the_name(json!({"term": {"neural": "x"}}), &[])]
#[case::field_in_bool(json!({"bool": {"must": {"match": {"neural": {"query": "x"}}}}}), &[])]
#[case::no_object(json!([on("a")]), &[])]
fn queries_are_found_in_others(#[case] query: Value, #[case] expected: &[&str]) {
    assert_eq!(found(json!({"query": query})), expected);
}

#[rstest]
#[case::post_filter(json!({"post_filter": on("a")}), &["a"])]
#[case::rescore(json!({"rescore": {"query": {"rescore_query": on("a")}}}), &["a"])]
#[case::rescores(json!({"rescore": [{"query": {"rescore_query": on("a")}}, {}, {"query": {"rescore_query": on("b")}}]}), &["a", "b"])]
#[case::filter(json!({"aggs": {"f": {"filter": on("a")}}}), &["a"])]
#[case::filters(json!({"aggregations": {"f": {"filters": {"filters": {"x": on("a"), "y": on("b")}}}}}), &["a", "b"])]
#[case::listed_filters(json!({"aggs": {"f": {"filters": {"filters": [on("a"), on("b")]}}}}), &["a", "b"])]
#[case::adjacency(json!({"aggs": {"f": {"adjacency_matrix": {"filters": {"x": on("a")}}}}}), &["a"])]
#[case::deep(json!({"aggs": {"t": {"terms": {"field": "neural"}, "aggs": {"f": {"filter": on("a")}}, "aggregations": {"g": {"filter": on("b")}}}}}), &["a", "b"])]
#[case::elsewhere(json!({"_source": on("a"), "size": 1}), &[])]
#[case::no_object(json!([1]), &[])]
fn queries_are_found_in_all_parts_of_a_search(#[case] body: Value, #[case] expected: &[&str]) {
    assert_eq!(found(body), expected);
}
