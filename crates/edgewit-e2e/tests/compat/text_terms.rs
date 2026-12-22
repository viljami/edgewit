//! `terms` and `range` on a `text` field: they compare the words of a text as the index has them, in lowercase, with
//! values that are not analyzed.
//! <https://docs.opensearch.org/3.10/query-dsl/term/terms/>
//! <https://docs.opensearch.org/3.10/query-dsl/term/range/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// The answer to `body` over six documents with ids `1` to `6`, the last with an empty text.
async fn search(body: &Value) -> (StatusCode, Value) {
    let index = unique_name("text-terms");
    let mappings = json!({"mappings": {"properties": {
        "t": {"type": "text"}, "u": {"type": "text"}, "hidden": {"type": "text", "index": false},
    }}});
    let created = put_index(&index, Some(&mappings)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let documents = [
        json!({"t": "new york"}),
        json!({"t": "new jersey", "u": "york"}),
        json!({"t": "yorker"}),
        json!({"t": "york new"}),
        json!({"t": "New-York 3 city"}),
        json!({"t": ""}),
    ];
    for (n, document) in documents.iter().enumerate() {
        let path = format!("/{index}/_doc/{}?refresh=true", n + 1);
        let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let answer = call(
        "POST",
        &format!("/{index}/_search"),
        Some(&body.to_string()),
    )
    .await;
    delete_index_quietly(&index).await;
    answer
}

/// The ids of the hits, sorted, which all score `score`.
fn ids(answer: &Value, score: f64) -> Vec<&str> {
    let hits = answer["hits"]["hits"].as_array();
    let hits = hits.unwrap_or_else(|| panic!("{answer}"));
    let mut ids: Vec<&str> = hits
        .iter()
        .inspect(|hit| assert_eq!(hit["_score"], score, "{hit}"))
        .map(|hit| hit["_id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    ids
}

#[rstest]
#[case::any_of_the_words(json!({"terms": {"t": ["york", "jersey"]}}), &["1", "2", "4", "5"])]
#[case::not_analyzed(json!({"terms": {"t": ["York", "new york"]}}), &[])]
#[case::number(json!({"terms": {"t": [3]}}), &["5"])]
#[case::from(json!({"range": {"t": {"gte": "york"}}}), &["1", "3", "4", "5"])]
#[case::after(json!({"range": {"t": {"gt": "york"}}}), &["3"])]
#[case::up_to(json!({"range": {"t": {"lte": "jersey"}}}), &["2", "5"])]
#[case::before(json!({"range": {"t": {"lt": "jersey"}}}), &["5"])]
#[case::uppercase_bounds(json!({"range": {"t": {"gte": "York", "lt": "a"}}}), &[])]
#[case::number_bounds(json!({"range": {"t": {"gte": 3, "lte": 3}}}), &["5"])]
#[case::without_bounds(json!({"range": {"t": {"gte": null}}}), &["1", "2", "3", "4", "5", "6"])]
#[case::query_string_in_any_case(json!({"query_string": {"query": "t:[York TO Yorker}"}}), &["1", "4", "5"])]
#[case::query_string_after(json!({"query_string": {"query": "t:>york"}}), &["3"])]
#[case::query_string_fields(
    json!({"query_string": {"query": "[jersey TO jet]", "fields": ["t", "u"]}}),
    &["2"]
)]
#[case::query_string_without_bounds(json!({"query_string": {"query": "t:[* TO *]"}}), &["1", "2", "3", "4", "5"])]
#[tokio::test]
async fn terms_and_ranges_find_the_words_of_a_text(
    #[case] query: Value,
    #[case] expected: &[&str],
) {
    let (_, answer) = search(&json!({"query": query})).await;
    assert_eq!(ids(&answer, 1.0), expected);
}

#[rstest]
#[case::terms(json!({"terms": {"t": ["york", "new"], "boost": 2.5}}), &["1", "2", "4", "5"])]
#[case::range(json!({"range": {"t": {"gte": "jersey", "lt": "new", "boost": 2.5}}}), &["2"])]
#[tokio::test]
async fn terms_and_ranges_of_a_text_score_their_boost(
    #[case] query: Value,
    #[case] expected: &[&str],
) {
    let (_, answer) = search(&json!({"query": query})).await;
    assert_eq!(ids(&answer, 2.5), expected);
}

#[rstest]
#[case::terms(json!({"terms": {"hidden": ["a"]}}))]
#[case::range(json!({"range": {"hidden": {"gte": "a"}}}))]
#[tokio::test]
async fn terms_and_ranges_need_a_text_that_is_indexed(#[case] query: Value) {
    let (status, answer) = search(&json!({"query": query})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        answer["error"]["root_cause"][0]["reason"],
        "failed to create query: Cannot search on field [hidden] since it is not indexed."
    );
}

#[rstest]
#[case::terms(json!({"terms": {"t": ["york", "jersey"]}}), "new <em>jersey</em>")]
#[case::range(json!({"range": {"t": {"gte": "ja", "lt": "k"}}}), "new <em>jersey</em>")]
#[tokio::test]
async fn terms_and_ranges_mark_the_words_they_find(#[case] query: Value, #[case] expected: &str) {
    let query = json!({"bool": {"must": [query], "filter": [{"ids": {"values": ["2"]}}]}});
    let body = json!({"query": query, "highlight": {"fields": {"t": {}}}});
    let (_, answer) = search(&body).await;
    let marked = &answer["hits"]["hits"][0]["highlight"]["t"];
    assert_eq!(*marked, json!([expected]), "{answer}");
}
