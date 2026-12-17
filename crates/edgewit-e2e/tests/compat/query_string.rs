//! The `query_string` query and the `q` URL parameter of `_search` and `_count`, as OpenSearch 3.10.1 answers
//! them. Only matching ids and counts are compared: scores of the Lucene syntax are not part of the contract.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/query-string/>

use std::fmt::Write;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const DOCUMENTS: [&str; 4] = [
    r#"{"title":"quick brown fox","body":"the lazy dog","k":"a","n":1}"#,
    r#"{"title":"lazy dogs","body":"dogs sleep all day","k":"b","n":2}"#,
    r#"{"title":"brown bread","body":"bread with butter","n":3}"#,
    r#"{"title":"foxes","body":"a fox and a quick dog","k":"c","n":10}"#,
];

/// A fresh one-shard index holding [`DOCUMENTS`] with ids `1` to `4`.
async fn index_with_text(prefix: &str) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "title": {"type": "text"}, "body": {"type": "text"}, "k": {"type": "keyword"}, "n": {"type": "long"},
        }},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let mut bulk = String::new();
    for (n, doc) in DOCUMENTS.iter().enumerate() {
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{}\"}}}}\n{doc}", n + 1).unwrap();
    }
    let (status, answer) = call("POST", &format!("/{name}/_bulk?refresh=true"), Some(&bulk)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    name
}

/// The ids of the hits, sorted.
fn hit_ids(answer: &Value) -> Vec<String> {
    let mut ids: Vec<String> = answer["hits"]["hits"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

#[rstest]
#[case::one_field(json!({"query": "fox", "default_field": "title"}), &["1"])]
#[case::every_field(json!({"query": "fox"}), &["1", "4"])]
#[case::listed_fields(json!({"query": "butter OR sleep", "fields": ["title", "body"]}), &["2", "3"])]
#[case::field_and_operator(json!({"query": "title:brown AND body:bread"}), &["3"])]
#[case::grouped_field(json!({"query": "title:(quick OR lazy)"}), &["1", "2"])]
#[case::excluded_term(json!({"query": "brown -bread", "default_field": "title"}), &["1"])]
#[case::default_and(json!({"query": "lazy dog", "default_field": "body", "default_operator": "AND"}), &["1"])]
#[case::keyword(json!({"query": "k:a"}), &["1"])]
#[case::inclusive_range(json!({"query": "n:[2 TO 3]"}), &["2", "3"])]
#[case::open_range(json!({"query": "n:>=3"}), &["3", "4"])]
#[case::phrase(json!({"query": "body:\"quick dog\""}), &["4"])]
#[case::prefix(json!({"query": "title:fox*"}), &["1", "4"])]
#[case::exists(json!({"query": "_exists_:k"}), &["1", "2", "4"])]
#[case::missing(json!({"query": "NOT _exists_:k"}), &["3"])]
#[case::everything(json!({"query": "*"}), &["1", "2", "3", "4"])]
#[tokio::test]
async fn query_string_matches_lucene_syntax(#[case] options: Value, #[case] expected: &[&str]) {
    let index = index_with_text("qs").await;
    let body = json!({"query": {"query_string": options}}).to_string();

    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;

    delete_index_quietly(&index).await;
    assert_eq!(hit_ids(&answer), expected, "{answer}");
}

#[tokio::test]
async fn q_parameter_replaces_the_body_query() {
    let index = index_with_text("qs-url").await;

    let by_field = ok("GET", &format!("/{index}/_search?q=title:fox"), None).await;
    let with_df = ok("GET", &format!("/{index}/_search?q=brown&df=title"), None).await;
    let with_and = ok(
        "GET",
        &format!("/{index}/_search?q=lazy%20dog&df=body&default_operator=AND"),
        None,
    )
    .await;
    let over_body = ok(
        "POST",
        &format!("/{index}/_search?q=k:b"),
        Some(r#"{"query":{"match_all":{}},"size":5}"#),
    )
    .await;
    let count = ok("GET", &format!("/{index}/_count?q=n:%3E1"), None).await;

    delete_index_quietly(&index).await;
    assert_eq!(hit_ids(&by_field), ["1"], "{by_field}");
    assert_eq!(hit_ids(&with_df), ["1", "3"], "{with_df}");
    assert_eq!(hit_ids(&with_and), ["1"], "{with_and}");
    assert_eq!(hit_ids(&over_body), ["2"], "{over_body}");
    assert_eq!(count["count"], 3, "{count}");
}

#[rstest]
#[case::unclosed_group("title:(fox")]
#[case::unclosed_phrase("\"quick fox")]
#[case::leading_wildcard_off("*ox")]
#[tokio::test]
async fn query_string_refuses_malformed_syntax(#[case] text: &str) {
    let index = index_with_text("qs-bad").await;
    let mut options = json!({"query": text, "default_field": "title"});
    if text.starts_with('*') {
        options["allow_leading_wildcard"] = json!(false);
    }
    let body = json!({"query": {"query_string": options}}).to_string();

    let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;

    delete_index_quietly(&index).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
}
