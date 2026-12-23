//! `profile`: what each part of a search took.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/#the-profile-object>
//!
//! Counts and children are each engine's own (ADR 0182): the tests compare names, descriptions and keys.

use std::fmt::Write;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

async fn index() -> String {
    let index = unique_name("profiled");
    let body = json!({
        "settings": {"number_of_replicas": 0},
        "mappings": {"properties": {
            "t": {"type": "text"}, "k": {"type": "keyword"}, "n": {"type": "integer"},
            "late": {"type": "keyword"},
        }},
    });
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let mut bulk = String::new();
    for n in 0..9 {
        let (text, key) = (["red fox", "blue fox", "red car"][n % 3], ["a", "b"][n % 2]);
        let mut doc = json!({"t": text, "k": key, "n": n});
        if n > 3 {
            doc["late"] = "yes".into();
        }
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{n}\"}}}}\n{doc}").unwrap();
    }
    let path = format!("/{index}/_bulk?refresh=true");
    let (status, answer) = call("POST", &path, Some(&bulk)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    index
}

/// The keys of `object` but for the figures of slices, which OpenSearch adds when it searches a shard in several threads.
fn keys(object: &Value) -> Vec<&str> {
    let of_slices = |key: &&str| {
        ["avg_", "max_", "min_"]
            .iter()
            .any(|start| key.starts_with(start))
    };
    let keys = object.as_object().into_iter().flatten();
    let mut keys: Vec<&str> = keys
        .map(|(key, _)| key.as_str())
        .filter(|key| !of_slices(key))
        .collect();
    keys.sort_unstable();
    keys
}

#[tokio::test]
async fn a_shard_shows_its_query_collector_aggregations_and_fetch() {
    let index = index().await;
    let search = json!({"profile": true, "query": {"match": {"t": "fox"}}, "aggs": {"m": {"min": {"field": "n"}}}});

    let (status, answer) = call(
        "POST",
        &format!("/{index}/_search"),
        Some(&search.to_string()),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{answer}");
    let shards = answer["profile"]["shards"].as_array().expect("shards");
    let [shard] = shards.as_slice() else {
        panic!("{answer}")
    };
    let id = shard["id"].as_str().unwrap_or_default();
    assert!(
        id.starts_with('[') && id.ends_with(&format!("][{index}][0]")),
        "{id}"
    );
    let (search, agg) = (&shard["searches"][0], &shard["aggregations"][0]);
    let query = &search["query"][0];
    for timed in [query, agg, &shard["fetch"][0], &search["collector"][0]] {
        assert!(timed["time_in_nanos"].as_u64() > Some(0), "{timed}");
    }
    assert!(search["rewrite_time"].as_u64() > Some(0), "{search}");
    insta::assert_json_snapshot!(json!({
        "shard": keys(shard),
        "search": keys(search),
        "query": [query["type"], query["description"], keys(&query["breakdown"])],
        "aggregation": [agg["type"], agg["description"], keys(&agg["breakdown"]), agg["breakdown"]["collect_count"]],
        "fetch": [shard["fetch"][0]["type"], shard["fetch"][0]["description"]],
        "collector": [search["collector"][0]["reason"], search["collector"][0]["children"][1]["reason"]],
    }));
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn clauses_have_their_names() {
    let index = index().await;
    let queries = [
        json!({"term": {"k": "a"}}),
        json!({"match": {"t": "fox"}}),
        json!({"match": {"t": "red fox"}}),
        json!({"match": {"t": {"query": "fox", "boost": 3}}}),
        json!({"match_phrase": {"t": "red fox"}}),
        json!({"range": {"n": {"gte": 3}}}),
        json!({"exists": {"field": "late"}}),
        json!({"constant_score": {"filter": {"match": {"t": "fox"}}}}),
        json!({"bool": {"must": [{"match": {"t": "fox"}}], "must_not": [{"match": {"t": "red"}}]}}),
        json!({"dis_max": {"queries": [{"match": {"t": "red"}}, {"match": {"t": "fox"}}], "tie_breaker": 0.5}}),
        json!({"query_string": {"query": "t:red AND t:fox"}}),
        json!({"match_all": {}}),
    ];
    let mut shown = Vec::new();
    for query in queries {
        let search = json!({"profile": true, "query": query}).to_string();
        let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&search)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let query = &answer["profile"]["shards"][0]["searches"][0]["query"][0];
        shown.push(json!([query["type"], query["description"]]));
    }
    insta::assert_json_snapshot!(shown);
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::text("\"true\"", json!([200, true]))]
#[case::off("false", json!([200, false]))]
#[case::other_text("\"yes\"", json!([400, "illegal_argument_exception", "Failed to parse value [yes] as only [true] or [false] are allowed."]))]
#[case::null("null", json!([400, "parsing_exception", "Unknown key for a VALUE_NULL in [profile]."]))]
#[case::list("[]", json!([400, "parsing_exception", "Unknown key for a START_ARRAY in [profile]."]))]
#[tokio::test]
async fn profile_is_a_boolean(#[case] value: &str, #[case] expected: Value) {
    let index = index().await;
    let body = format!("{{\"profile\":{value}}}");
    let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
    let error = &answer["error"];
    let found = if error.is_null() {
        json!([status.as_u16(), answer.get("profile").is_some()])
    } else {
        json!([status.as_u16(), error["type"], error["reason"]])
    };
    assert_eq!(found, expected);
    delete_index_quietly(&index).await;
}
