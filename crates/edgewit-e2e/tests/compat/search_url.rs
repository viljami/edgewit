//! `sort`, `version`, `seq_no_primary_term`, `track_scores` and `allow_partial_search_results` in the URL of
//! `_search`, as OpenSearch 3.10.1 takes them; its own `_reindex` from a remote cluster sends three of them.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Three documents: `n` is 1 to 3, `odd` whether it is.
async fn three() -> String {
    let name = unique_name("search-url");
    let body = json!({"settings": {"number_of_shards": 1, "number_of_replicas": 0}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let lines = (1..4).fold(String::new(), |lines, n| {
        lines
            + &format!(
                "{{\"index\":{{\"_id\":\"{n}\"}}}}\n{{\"n\":{n},\"odd\":{}}}\n",
                n % 2
            )
    });
    let path = format!("/{name}/_bulk?refresh=true");
    assert_eq!(ok("POST", &path, Some(&lines)).await["errors"], false);
    name
}

#[rstest]
#[case::descending("sort=n:desc", "{}", json!([["3", [3]], ["2", [2]], ["1", [1]]]))]
#[case::ascending_without_a_direction("sort=n", "{}", json!([["1", [1]], ["2", [2]], ["3", [3]]]))]
#[case::two("sort=odd,n:desc", "{}", json!([["2", [0, 2]], ["3", [1, 3]], ["1", [1, 1]]]))]
#[case::after_the_body("sort=n:desc", r#"{"sort":["odd"]}"#, json!([["2", [0, 2]], ["3", [1, 3]], ["1", [1, 1]]]))]
#[case::after_one_in_the_body("sort=n:desc", r#"{"sort":{"odd":"desc"}}"#, json!([["3", [1, 3]], ["1", [1, 1]], ["2", [0, 2]]]))]
#[case::in_index_order("sort=_doc:asc", "", json!([["1", [0]], ["2", [1]], ["3", [2]]]))]
#[case::another_direction_sorts_nothing("sort=n:DESC", "{}", json!([["1", null], ["2", null], ["3", null]]))]
#[case::empty("sort=", "{}", json!([["1", null], ["2", null], ["3", null]]))]
#[tokio::test]
async fn sort_adds_to_the_body(#[case] query: &str, #[case] body: &str, #[case] expected: Value) {
    let index = three().await;
    let answer = ok("POST", &format!("/{index}/_search?{query}"), Some(body)).await;
    let hits: Vec<Value> = answer["hits"]["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| json!([hit["_id"], hit["sort"]]))
        .collect();
    assert_eq!(json!(hits), expected);
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::version("version=true", "{}", json!({"_version": 1}))]
#[case::no_version("version=false", r#"{"version":true}"#, json!({}))]
#[case::empty("version=", r#"{"version":true}"#, json!({}))]
#[case::seq_no("seq_no_primary_term=true", "{}", json!({"_seq_no": 0, "_primary_term": 1}))]
#[case::no_seq_no("seq_no_primary_term=false", r#"{"seq_no_primary_term":true}"#, json!({}))]
#[tokio::test]
async fn version_and_seq_no_replace_the_body(
    #[case] query: &str,
    #[case] body: &str,
    #[case] expected: Value,
) {
    let index = three().await;
    let path = format!("/{index}/_search?{query}&size=1&_source=false");
    let mut answer = ok("POST", &path, Some(body)).await;
    let hit = answer["hits"]["hits"][0].as_object_mut().unwrap();
    for common in ["_index", "_id", "_score"] {
        assert!(hit.remove(common).is_some(), "{common}");
    }
    assert_eq!(json!(hit), expected);
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn track_scores_scores_a_sorted_search() {
    let index = three().await;
    for (tracked, score) in [("true", json!(1.0)), ("false", Value::Null)] {
        let path = format!("/{index}/_search?sort=n&size=1&track_scores={tracked}");
        let answer = ok("GET", &path, None).await;
        assert_eq!(answer["hits"]["max_score"], score);
        assert_eq!(answer["hits"]["hits"][0]["_score"], score);
    }
    delete_index_quietly(&index).await;
}

/// What OpenSearch's `_reindex` asks a remote cluster for.
#[tokio::test]
async fn a_reindex_of_opensearch_reads_every_document() {
    let index = three().await;
    let path = format!(
        "/{index}/_search?scroll=5m&sort=_doc%3Aasc&size=2&allow_partial_search_results=false&version=false"
    );
    let body = r#"{"query":{"match_all":{"boost":1.0}},"_source":true}"#;
    let page = ok("POST", &path, Some(body)).await;
    let ids = |page: &Value| -> Vec<Value> {
        let hits = page["hits"]["hits"].as_array().unwrap();
        hits.iter().map(|hit| hit["_id"].clone()).collect()
    };
    assert_eq!(ids(&page), ["1", "2"]);
    let next = json!({"scroll": "5m", "scroll_id": page["_scroll_id"]}).to_string();
    assert_eq!(
        ids(&ok("POST", "/_search/scroll", Some(&next)).await),
        ["3"]
    );
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::version("version")]
#[case::seq_no("seq_no_primary_term")]
#[case::track_scores("track_scores")]
#[case::partial("allow_partial_search_results")]
#[tokio::test]
async fn a_value_that_is_no_boolean_is_refused(#[case] name: &str) {
    let index = three().await;
    let (status, answer) = call("GET", &format!("/{index}/_search?{name}=x"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        answer["error"]["reason"],
        "Failed to parse value [x] as only [true] or [false] are allowed."
    );
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn a_sort_on_an_unmapped_field_is_refused() {
    let index = three().await;
    let (status, answer) = call("GET", &format!("/{index}/_search?sort=a:b:asc"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        answer["error"]["root_cause"][0]["reason"],
        "No mapping found for [a:b] in order to sort on"
    );
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::size("size=2", r#"{"size":1}"#, &["1", "2"])]
#[case::from("from=1", r#"{"from":2,"size":1}"#, &["2"])]
#[case::both("from=2&size=5", "{}", &["3"])]
#[tokio::test]
async fn from_and_size_replace_the_body(
    #[case] query: &str,
    #[case] body: &str,
    #[case] expected: &[&str],
) {
    let index = three().await;
    let answer = ok("POST", &format!("/{index}/_search?{query}"), Some(body)).await;
    let hits = answer["hits"]["hits"].as_array().unwrap();
    let ids: Vec<&Value> = hits.iter().map(|hit| &hit["_id"]).collect();
    assert_eq!(ids, expected);
    delete_index_quietly(&index).await;
}

/// `request_cache`, batches, `stats` and `search_pipeline=_none` say how OpenSearch works, not what it answers.
#[tokio::test]
async fn parameters_of_caches_and_batches_change_no_hits() {
    let index = three().await;
    let plain = ok("GET", &format!("/{index}/_search"), None).await;
    for query in [
        "request_cache=true",
        "request_cache",
        "batched_reduce_size=2",
        "ccs_minimize_roundtrips=false",
        "max_concurrent_shard_requests=1",
        "pre_filter_shard_size=1",
        "search_pipeline=_none",
        "stats=a,b",
    ] {
        let answer = ok("GET", &format!("/{index}/_search?{query}"), None).await;
        assert_eq!(answer["hits"], plain["hits"], "{query}");
    }
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::cache(
    "request_cache=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::roundtrips(
    "ccs_minimize_roundtrips=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::batch("batched_reduce_size=1", "batchedReduceSize must be >= 2")]
#[case::shards(
    "max_concurrent_shard_requests=0",
    "maxConcurrentShardRequests must be >= 1"
)]
#[case::filter("pre_filter_shard_size=0", "preFilterShardSize must be >= 1")]
#[case::pipeline("search_pipeline=x", "Pipeline x is not defined")]
#[case::size("size=x", "Failed to parse int parameter [size] with value [x]")]
#[case::batch_number(
    "batched_reduce_size=",
    "Failed to parse int parameter [batched_reduce_size] with value []"
)]
#[case::a_scroll(
    "request_cache=true&scroll=1m",
    "Validation Failed: 1: [request_cache] cannot be used in a scroll context;"
)]
#[case::a_bounded_total(
    "rest_total_hits_as_int=true&track_total_hits=2",
    "[rest_total_hits_as_int] cannot be used if the tracking of total hits is not accurate, got 2"
)]
#[tokio::test]
async fn a_wrong_value_is_refused(#[case] query: &str, #[case] reason: &str) {
    let index = three().await;
    let (status, answer) = call("GET", &format!("/{index}/_search?{query}"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(answer["error"]["reason"], reason);
    if let Some(value) = reason.strip_prefix("Failed to parse int parameter ") {
        let (_, value) = value.split_once("with value ").unwrap();
        let text = value.trim_start_matches('[').trim_end_matches(']');
        assert_eq!(
            answer["error"]["caused_by"],
            json!({"type": "number_format_exception", "reason": format!("For input string: \"{text}\"")})
        );
    }
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::counted("track_total_hits=true", json!(3))]
#[case::counted_by_default("", json!(3))]
#[case::not_counted("track_total_hits=false", json!(-1))]
#[case::below_zero("track_total_hits=-1", json!(-1))]
#[tokio::test]
async fn a_plain_total_is_whole_or_minus_one(#[case] query: &str, #[case] total: Value) {
    let index = three().await;
    let path = format!("/{index}/_search?rest_total_hits_as_int=true&{query}");
    assert_eq!(ok("GET", &path, None).await["hits"]["total"], total);
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::docvalues("docvalue_fields=n", r#"{"docvalue_fields":["odd"]}"#, json!({"_source": {"n": 1, "odd": 1}, "fields": {"n": [1], "odd": [1]}}))]
#[case::stored("stored_fields=n", "{}", json!({}))]
#[case::the_source("stored_fields=_source", "{}", json!({"_source": {"n": 1, "odd": 1}}))]
#[tokio::test]
async fn fields_of_the_url_are_shown(
    #[case] query: &str,
    #[case] body: &str,
    #[case] expected: Value,
) {
    let index = three().await;
    let path = format!("/{index}/_search?size=1&{query}");
    let mut answer = ok("POST", &path, Some(body)).await;
    let hit = answer["hits"]["hits"][0].as_object_mut().unwrap();
    for common in ["_index", "_id", "_score"] {
        assert!(hit.remove(common).is_some(), "{common}");
    }
    assert_eq!(json!(hit), expected);
    delete_index_quietly(&index).await;
}
