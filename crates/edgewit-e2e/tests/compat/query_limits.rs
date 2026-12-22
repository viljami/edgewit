//! How large one query may be: the clauses of one `bool` and the values of one `terms` query.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/search-settings/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// `count` words, `w0 w1 ...`.
fn words(count: usize) -> String {
    let words: Vec<String> = (0..count).map(|n| format!("w{n}")).collect();
    words.join(" ")
}

/// An index with a `text` field `t` and a `keyword` field `k`, and `settings`.
async fn index(settings: &Value) -> String {
    let name = unique_name("limits");
    let body = json!({
        "settings": settings,
        "mappings": {"properties": {"t": {"type": "text"}, "k": {"type": "keyword"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    name
}

async fn search(index: &str, query: &Value) -> (StatusCode, Value) {
    let body = json!({"query": query}).to_string();
    call("POST", &format!("/{index}/_search"), Some(&body)).await
}

#[rstest]
#[case::match_words(|n| json!({"match": {"t": words(n)}}), "failed to create query: maxClauseCount is set to 1024")]
#[case::should(
    |n| json!({"bool": {"should": vec![json!({"term": {"k": "a"}}); n]}}),
    "failed to create query: maxClauseCount is set to 1024"
)]
#[case::all_kinds_of_clause(
    |n| json!({"bool": {
        "must": [{"term": {"k": "a"}}], "must_not": [{"term": {"k": "b"}}],
        "filter": vec![json!({"term": {"k": "a"}}); n - 2],
    }}),
    "failed to create query: maxClauseCount is set to 1024"
)]
#[case::simple_query_string(
    |n| json!({"simple_query_string": {"query": words(n), "fields": ["t"]}}),
    "failed to create query: maxClauseCount is set to 1024"
)]
#[case::query_string(|n| json!({"query_string": {"query": words(n), "fields": ["t"]}}), "Failed to parse query [w0 w1 ")]
#[case::query_string_group(
    |n| json!({"query_string": {"query": format!("k:a AND ({})", words(n)), "fields": ["t"]}}),
    "Failed to parse query [k:a AND (w0 w1 "
)]
#[tokio::test]
async fn a_bool_holds_1024_clauses(#[case] query: fn(usize) -> Value, #[case] reason: &str) {
    let name = index(&json!({})).await;

    // 1000 rather than 1024: OpenSearch also counts the clauses of the whole query, a group's among them.
    let (fits, answer) = search(&name, &query(1000)).await;
    let (too_large, error) = search(&name, &query(1025)).await;

    delete_index_quietly(&name).await;
    assert_eq!(fits, StatusCode::OK, "{answer}");
    assert_eq!(too_large, StatusCode::BAD_REQUEST, "{error}");
    let cause = &error["error"]["root_cause"][0];
    assert_eq!(cause["type"], "query_shard_exception");
    assert!(
        cause["reason"].as_str().unwrap().starts_with(reason),
        "{cause}"
    );
}

#[tokio::test]
async fn terms_holds_as_many_values_as_its_index_allows() {
    let name = index(&json!({"index.max_terms_count": 2})).await;
    let three = json!({"terms": {"k": ["a", "b", "c"]}});

    let (fits, answer) = search(&name, &json!({"terms": {"k": ["a", "b"]}})).await;
    let (refused, error) = search(&name, &three).await;
    let settings = ok("GET", &format!("/{name}/_settings"), None).await;
    let raise = json!({"index": {"max_terms_count": 3}}).to_string();
    ok("PUT", &format!("/{name}/_settings"), Some(&raise)).await;
    let (raised, _) = search(&name, &three).await;

    delete_index_quietly(&name).await;
    assert_eq!(fits, StatusCode::OK, "{answer}");
    assert_eq!(refused, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(
        error["error"]["root_cause"][0]["reason"],
        "failed to create query: The number of terms [3] used in the Terms Query request has exceeded the allowed \
         maximum of [2]. This maximum can be set by changing the [index.max_terms_count] index level setting.",
        "{error}"
    );
    assert_eq!(settings[&name]["settings"]["index"]["max_terms_count"], "2");
    assert_eq!(raised, StatusCode::OK);
}
