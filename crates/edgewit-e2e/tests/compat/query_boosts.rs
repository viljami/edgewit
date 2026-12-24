//! The `boost` of a query and the `^` of a field, as OpenSearch 3.10.1 reads them.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::unique_name,
};

/// OpenSearch writes the whole query between the brackets, and Edgewit its name.
#[rstest]
#[case::term(json!({"term": {"k": {"value": "a", "boost": -1}}}))]
#[case::terms(json!({"terms": {"k": ["a"], "boost": "-1"}}))]
#[case::full_text(json!({"match": {"t": {"query": "a", "boost": -0.5}}}))]
#[case::minus_zero(json!({"match": {"t": {"query": "a", "boost": -0.0}}}))]
#[case::range(json!({"range": {"n": {"gte": 1, "boost": -1}}}))]
#[case::exists(json!({"exists": {"field": "k", "boost": -1}}))]
#[case::constant_score(json!({"constant_score": {"filter": {"match_all": {}}, "boost": -1}}))]
#[case::dis_max(json!({"dis_max": {"queries": [{"match_all": {}}], "boost": -1}}))]
#[case::boosting(json!({"boosting": {"positive": {"match_all": {}}, "negative": {"match_all": {}}, "negative_boost": 0.5, "boost": -1}}))]
#[case::function_score(json!({"function_score": {"boost": -1}}))]
#[case::match_none(json!({"match_none": {"boost": -1}}))]
#[case::query_string(json!({"query_string": {"query": "a", "boost": -1}}))]
#[case::a_field_of_query_string(json!({"query_string": {"query": "a", "fields": ["t^-1"]}}))]
#[case::a_field_of_multi_match(json!({"multi_match": {"query": "a", "fields": ["t^-1"]}}))]
#[case::knn(json!({"knn": {"v": {"vector": [1], "k": 1, "boost": -1}}}))]
#[tokio::test]
async fn a_boost_below_zero_is_refused(#[case] query: Value) {
    let (status, kind, reason) = search_refused(&query).await;

    assert_eq!((status, kind.as_str()), (400, "illegal_argument_exception"));
    let starts = reason.starts_with("negative [boost] are not allowed in [");
    let ends = reason.ends_with("], use a value between 0 and 1 to deboost");
    assert!(starts && ends, "{reason}");
}

#[rstest]
#[case::term(json!({"term": {"k": {"value": "a", "boost": "x"}}}))]
#[case::full_text(json!({"match": {"t": {"query": "a", "boost": "x"}}}))]
#[case::a_field(json!({"multi_match": {"query": "a", "fields": ["t^x"]}}))]
#[tokio::test]
async fn a_boost_is_a_number(#[case] query: Value) {
    let expected = (
        400,
        "number_format_exception".to_owned(),
        "For input string: \"x\"".to_owned(),
    );
    assert_eq!(search_refused(&query).await, expected);
}

#[rstest]
#[case::below_zero(json!({"bool": {"boost": -1}}))]
#[case::no_number(json!({"bool": {"boost": "x"}}))]
#[tokio::test]
async fn a_bool_names_its_boost(#[case] query: Value) {
    let (status, kind, reason) = search_refused(&query).await;

    assert_eq!((status, kind.as_str()), (400, "x_content_parse_exception"));
    assert_eq!(reason, "[1:27] [bool] failed to parse field [boost]");
}

#[tokio::test]
async fn a_script_score_is_built_with_its_boost() {
    let script = json!({"lang": "knn", "source": "knn_score", "params": {"field": "v", "query_value": [1], "space_type": "l2"}});
    let query =
        json!({"script_score": {"query": {"match_all": {}}, "script": script, "boost": -1}});
    let (status, kind, reason) = search_refused(&query).await;

    assert_eq!((status, kind.as_str()), (400, "x_content_parse_exception"));
    assert_eq!(
        reason,
        "Failed to build [script_score] after last required field arrived"
    );
}

async fn search_refused(query: &Value) -> (u16, String, String) {
    let index = unique_name("boosts");
    let mappings = json!({"mappings": {"properties": {"k": {"type": "keyword"}, "t": {"type": "text"}, "n": {"type": "integer"}}}});
    ok("PUT", &format!("/{index}"), Some(&mappings.to_string())).await;
    let body = json!({"query": query}).to_string();
    let answer = refused("POST", &format!("/{index}/_search"), Some(&body)).await;
    ok("DELETE", &format!("/{index}"), None).await;
    answer
}

/// The last weight of a field that is named twice counts. In a query string, a name without one keeps the weight from before.
#[rstest]
#[case::last_weight("query_string", json!(["t^3", "t^2"]), 2.0)]
#[case::kept("query_string", json!(["t^3", "t"]), 3.0)]
#[case::kept_twice("query_string", json!(["t", "t^3", "t", "t"]), 3.0)]
#[case::written_out("query_string", json!(["t^3", "t^1"]), 1.0)]
#[case::simple("simple_query_string", json!(["t^3", "t"]), 3.0)]
#[case::not_in_multi_match("multi_match", json!(["t^3", "t"]), 1.0)]
#[tokio::test]
async fn a_field_named_twice(#[case] kind: &str, #[case] fields: Value, #[case] weight: f64) {
    let index = unique_name("twice");
    call(
        "PUT",
        &format!("/{index}/_doc/1?refresh=true"),
        Some(r#"{"t": "fox"}"#),
    )
    .await;
    let mut scores = Vec::new();
    for fields in [json!(["t"]), fields] {
        let body = json!({"query": {kind: {"query": "fox", "fields": fields}}}).to_string();
        let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
        scores.push(answer["hits"]["max_score"].as_f64().unwrap());
    }
    ok("DELETE", &format!("/{index}"), None).await;

    assert!((scores[0] * weight - scores[1]).abs() < 1e-5, "{scores:?}");
}
