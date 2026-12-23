//! What `query_string` looks for in a `text` field: patterns, fuzzy words and bounds in the letters of the analyzer's
//! tokens, and `>` and `<` after a field.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/query-string/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// `w` and `one` (whitespace, keyword) keep capitals, `t` (standard) does not.
async fn index_with_capitals() -> String {
    let index = unique_name("qs-letters");
    let text = |analyzer: &str| json!({"type": "text", "analyzer": analyzer});
    let body = json!({"mappings": {"properties": {
        "w": text("whitespace"), "one": text("keyword"), "t": text("standard"), "n": {"type": "long"},
    }}});
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    for (n, text) in ["ABC def", "abc DEF", "the FOX"].iter().enumerate() {
        let path = format!("/{index}/_doc/{}?refresh=true", n + 1);
        let document = json!({"w": text, "one": text, "t": text, "n": n + 1});
        let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    index
}

/// The ids and scores of the hits of `query`, by id.
async fn hits(query: &Value) -> Vec<(String, f64)> {
    let index = index_with_capitals().await;
    let body = json!({ "query": query }).to_string();
    let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
    delete_index_quietly(&index).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let mut hits: Vec<_> = answer["hits"]["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| {
            let id = hit["_id"].as_str().unwrap().to_owned();
            (id, hit["_score"].as_f64().unwrap())
        })
        .collect();
    hits.sort_by(|a, b| a.0.cmp(&b.0));
    hits
}

async fn ids(options: Value) -> Vec<String> {
    let hits = hits(&json!({ "query_string": options })).await;
    hits.into_iter().map(|(id, _)| id).collect()
}

#[rstest]
#[case::prefix(json!({"query": "w:AB*"}), &["1"])]
#[case::wildcard(json!({"query": "w:a?c"}), &["2"])]
#[case::fuzzy(json!({"query": "w:ABD~1"}), &["1"])]
#[case::regular_expression(json!({"query": "w:/F.+/"}), &["3"])]
#[case::range(json!({"query": "w:[AB TO AD]"}), &["1"])]
#[case::whole_value(json!({"query": "one:ABC*"}), &["1"])]
#[case::lowercased(json!({"query": "t:AB*"}), &["1", "2"])]
#[case::analyzer_that_keeps(json!({"query": "t:AB*", "analyzer": "whitespace"}), &[])]
#[case::analyzer_that_lowercases(json!({"query": "w:ABD~1", "analyzer": "standard"}), &["2"])]
#[tokio::test]
async fn patterns_are_in_the_letters_of_the_analyzer(
    #[case] options: Value,
    #[case] expected: &[&str],
) {
    assert_eq!(ids(options).await, expected);
}

#[rstest]
#[case::after_a_field(json!({"query": "n:>=2"}), &["2", "3"])]
#[case::in_a_group(json!({"query": "n:(>1 AND <3)"}), &["2"])]
#[case::default_field(json!({"query": ">2", "default_field": "n"}), &["3"])]
#[case::a_word_of_fields(json!({"query": ">abc", "fields": ["t"]}), &["1", "2"])]
#[case::a_run_of_words(json!({"query": "t:(>def zzz)"}), &["3"])]
#[case::nothing_after_it(json!({"query": "t:> abc", "fields": ["t"]}), &["1", "2"])]
#[case::wildcard(json!({"query": "t:>abc*"}), &[])]
#[tokio::test]
async fn a_comparison_needs_a_field(#[case] options: Value, #[case] expected: &[&str]) {
    assert_eq!(ids(options).await, expected);
}

#[tokio::test]
async fn a_comparison_takes_a_boost() {
    let query = json!({"query_string": {"query": "n:>2^3"}});
    assert_eq!(hits(&query).await, [("3".to_owned(), 3.0)]);
}

/// What only excludes scores 0 in `query_string` and 1 in `simple_query_string`.
#[rstest]
#[case::query_string("query_string", 0.0)]
#[case::simple_query_string("simple_query_string", 1.0)]
#[tokio::test]
async fn a_query_that_only_excludes(#[case] kind: &str, #[case] score: f64) {
    let query = json!({kind: {"query": "-fox", "fields": ["t"]}});
    let expected = ["1", "2"].map(|id| (id.to_owned(), score));
    assert_eq!(hits(&query).await, expected);
}
