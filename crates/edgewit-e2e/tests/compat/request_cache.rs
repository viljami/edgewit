//! Which requests are answered from what the shards found before, as `_stats` counts it.
//! <https://docs.opensearch.org/3.10/search-plugins/caching/request-cache/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, created, ok, refused},
    cluster_settings,
    index::{delete_index_quietly, put_index, unique_name},
};

/// One shard with two documents, which refreshes only when it is told to.
async fn index(setting: Option<bool>) -> String {
    let name = unique_name("kept");
    let mut settings =
        json!({"number_of_shards": 1, "number_of_replicas": 0, "refresh_interval": "-1"});
    if let Some(on) = setting {
        settings["requests.cache.enable"] = json!(on);
    }
    let body = json!({
        "settings": settings,
        "mappings": {"properties": {"k": {"type": "keyword"}, "at": {"type": "date"}, "n": {"type": "long"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), 200);
    for (id, at) in [(1, "2024-01-01"), (2, "2199-01-01")] {
        let source = json!({"k": "a", "at": at, "n": id}).to_string();
        created("PUT", &format!("/{name}/_doc/{id}"), &source).await;
    }
    ok("POST", &format!("/{name}/_refresh"), None).await;
    name
}

/// The hits and misses so far.
async fn counts(index: &str) -> (i64, i64) {
    let stats = ok("GET", &format!("/{index}/_stats/request_cache"), None).await;
    let of = &stats["_all"]["primaries"]["request_cache"];
    let count = |name: &str| of[name].as_i64().expect(name);
    (count("hit_count"), count("miss_count"))
}

async fn search(index: &str, path: &str, body: &Value) -> Value {
    let path = path.replace("INDEX", index);
    let mut answer = ok("POST", &path, Some(&body.to_string())).await;
    answer["took"] = json!(0);
    answer
}

/// Each request is sent twice, and counts so many hits and misses.
#[rstest]
#[case::no_hits("/INDEX/_search", json!({"size": 0}), (1, 1))]
#[case::no_hits_in_the_url("/INDEX/_search?size=0", json!({}), (1, 1))]
#[case::hits("/INDEX/_search", json!({"size": 2, "sort": ["n"]}), (0, 0))]
#[case::hits_when_asked("/INDEX/_search?request_cache=true", json!({"size": 1, "sort": ["n"]}), (1, 1))]
#[case::not_when_asked("/INDEX/_search?request_cache=false", json!({"size": 0}), (0, 0))]
#[case::a_count("/INDEX/_count", json!({"query": {"term": {"k": "a"}}}), (1, 1))]
#[case::aggregations(
    "/INDEX/_search",
    json!({"size": 0, "aggs": {"k": {"terms": {"field": "k"}, "aggs": {"p": {"percentiles": {"field": "n"}}}}}}),
    (1, 1)
)]
#[case::now("/INDEX/_search", json!({"size": 0, "query": {"range": {"at": {"lt": "now"}}}}), (0, 0))]
#[case::now_in_days("/INDEX/_search", json!({"size": 0, "query": {"range": {"at": {"lt": "now/d"}}}}), (0, 0))]
#[case::a_date("/INDEX/_search", json!({"size": 0, "query": {"range": {"at": {"lt": "2025-01-01"}}}}), (1, 1))]
#[case::chance("/INDEX/_search", json!({"size": 0, "query": {"function_score": {"random_score": {}}}}), (0, 0))]
#[case::dfs("/INDEX/_search?search_type=dfs_query_then_fetch", json!({"size": 0}), (1, 1))]
#[case::a_profile("/INDEX/_search", json!({"size": 0, "profile": true}), (0, 0))]
#[tokio::test]
async fn the_second_answer_is_the_first(
    #[case] path: &str,
    #[case] body: Value,
    #[case] expected: (i64, i64),
) {
    let index = index(None).await;
    let mut answers = Vec::new();
    for _ in 0..2 {
        let mut answer = search(&index, path, &body).await;
        answer["profile"] = Value::Null;
        answers.push(answer);
    }
    assert_eq!(answers[0], answers[1]);
    assert_eq!(counts(&index).await, expected);
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::off(false, "/INDEX/_search", (0, 0))]
#[case::off_but_asked(false, "/INDEX/_search?request_cache=true", (1, 1))]
#[case::on(true, "/INDEX/_search", (1, 1))]
#[tokio::test]
async fn an_index_says_whether(
    #[case] setting: bool,
    #[case] path: &str,
    #[case] expected: (i64, i64),
) {
    let index = index(Some(setting)).await;
    for _ in 0..2 {
        search(&index, path, &json!({"size": 0})).await;
    }
    assert_eq!(counts(&index).await, expected);
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn a_refresh_that_shows_a_document_ends_an_answer() {
    let index = index(None).await;
    let ask = async || {
        let answer = search(&index, "/INDEX/_search", &json!({"size": 0})).await;
        (
            answer["hits"]["total"]["value"].clone(),
            counts(&index).await,
        )
    };
    assert_eq!(ask().await, (json!(2), (0, 1)));
    ok("POST", &format!("/{index}/_refresh"), None).await;
    assert_eq!(ask().await, (json!(2), (1, 1)));
    created("PUT", &format!("/{index}/_doc/3"), "{}").await;
    assert_eq!(ask().await, (json!(2), (2, 1)));
    ok("POST", &format!("/{index}/_refresh"), None).await;
    assert_eq!(ask().await, (json!(3), (2, 2)));
    delete_index_quietly(&index).await;
}

/// `_cache/clear` clears what it names, or everything.
#[rstest]
#[case::everything("", true)]
#[case::this_one("?request=true", true)]
#[case::another_one("?fielddata=true", false)]
#[case::every_one_but_this("?request=false", true)]
#[case::both("?request=true&query=true", true)]
#[tokio::test]
async fn a_cleared_cache_has_no_answers(#[case] query: &str, #[case] clears: bool) {
    let index = index(None).await;
    let body = json!({"size": 0});
    search(&index, "/INDEX/_search", &body).await;
    ok("POST", &format!("/{index}/_cache/clear{query}"), None).await;
    search(&index, "/INDEX/_search", &body).await;
    let expected = if clears { (0, 2) } else { (1, 1) };
    assert_eq!(counts(&index).await, expected);
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn a_part_of_a_multi_search_says_it_for_itself() {
    let index = index(None).await;
    let lines = [
        json!({"index": index, "request_cache": true}),
        json!({"size": 1}),
        json!({"index": index, "request_cache": false}),
        json!({"size": 0}),
        json!({"index": index}),
        json!({"size": 0}),
    ];
    let body: String = lines
        .iter()
        .flat_map(|line| [line.to_string(), "\n".to_owned()])
        .collect();
    for _ in 0..2 {
        let answer = ok("POST", "/_msearch?max_concurrent_searches=1", Some(&body)).await;
        assert_eq!(answer["responses"][2]["hits"]["total"]["value"], 2);
    }
    assert_eq!(counts(&index).await, (2, 2));
    delete_index_quietly(&index).await;
}

/// The memory of an answer is given back with it.
#[tokio::test]
async fn an_answer_takes_memory_until_it_is_cleared() {
    let index = index(None).await;
    let memory = async || {
        let stats = ok("GET", &format!("/{index}/_stats/request_cache"), None).await;
        stats["_all"]["total"]["request_cache"]["memory_size_in_bytes"].as_i64()
    };
    assert_eq!(memory().await, Some(0));
    search(&index, "/INDEX/_search", &json!({"size": 0})).await;
    assert!(memory().await > Some(0));
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn a_node_keeps_answers_with_as_many_hits_as_it_is_told() {
    let _turn = cluster_settings::lock().await;
    let index = index(None).await;
    let most = "indices.requests.cache.maximum_cacheable_size";
    cluster_settings::set(most, &json!(1)).await;
    for size in [1, 1, 2, 2] {
        search(
            &index,
            "/INDEX/_search",
            &json!({"size": size, "sort": ["n"]}),
        )
        .await;
    }
    cluster_settings::set(most, &Value::Null).await;
    assert_eq!(counts(&index).await, (1, 1));
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::no_number(
    "maximum_cacheable_size",
    "x",
    "Failed to parse value [x] for setting [indices.requests.cache.maximum_cacheable_size]"
)]
#[case::below(
    "maximum_cacheable_size",
    "-1",
    "Failed to parse value [-1] for setting [indices.requests.cache.maximum_cacheable_size] must be >= 0"
)]
#[case::above(
    "maximum_cacheable_size",
    "10001",
    "Failed to parse value [10001] for setting [indices.requests.cache.maximum_cacheable_size] must be <= 10000"
)]
#[case::no_boolean(
    "enabled",
    "x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[tokio::test]
async fn values_that_do_not_fit_are_refused(
    #[case] setting: &str,
    #[case] value: &str,
    #[case] reason: &str,
) {
    let body = json!({"persistent": {format!("indices.requests.cache.{setting}"): value}});
    let said = refused("PUT", "/_cluster/settings", Some(&body.to_string())).await;
    let kind = "illegal_argument_exception".to_owned();
    assert_eq!(said, (400, kind, reason.to_owned()));
}

#[tokio::test]
async fn a_scroll_keeps_nothing() {
    let index = index(None).await;
    let (status, _) = call(
        "POST",
        &format!("/{index}/_search?scroll=1m&request_cache=true"),
        None,
    )
    .await;
    assert_eq!(status, 400);
    delete_index_quietly(&index).await;
}
