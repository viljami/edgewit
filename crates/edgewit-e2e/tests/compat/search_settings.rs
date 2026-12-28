//! The cluster settings that say how much a request may ask for (ADR 0444), as far as they can be tried on a server that
//! other tests use at the same time: `edgewit/tests/{cluster,search}_limits.rs` has the others.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/search-settings/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    cluster_settings,
    index::{delete_index_quietly, put_index, unique_name},
};

const KIND: &str = "illegal_argument_exception";

#[rstest]
#[case::no_shards("action.search.shard_count.limit", json!(0), "Failed to parse value [0] for setting [{}] must be >= 1")]
#[case::shards_by_word("action.search.shard_count.limit", json!("x"), "Failed to parse value [x] for setting [{}]")]
#[case::no_string("search.query.max_query_string_length", json!(0), "Failed to parse value [0] for setting [{}] must be >= 1")]
#[case::no_depth("search.query.max_query_nesting_depth", json!(0), "Failed to parse value [0] for setting [{}] must be >= 1")]
#[case::fewer_scrolls_than_none(
    "search.max_open_scroll_context",
    json!(-1),
    "Failed to parse value [-1] for setting [{}] must be >= 0"
)]
#[case::fewer_points_than_none(
    "search.max_open_pit_context",
    json!(-1),
    "Failed to parse value [-1] for setting [{}] must be >= 0"
)]
#[case::no_processors(
    "cluster.ingest.max_number_processors",
    json!(0),
    "Failed to parse value [0] for setting [{}] must be >= 1"
)]
#[case::a_table_by_word(
    "cat.shards.response.limit.number_of_shards",
    json!("many"),
    "Failed to parse value [many] for setting [{}]"
)]
#[case::half_closed(
    "cluster.indices.close.enable",
    json!("no"),
    "Failed to parse value [no] as only [true] or [false] are allowed."
)]
#[case::no_level(
    "cluster.search.request.slowlog.level",
    json!("loud"),
    "No enum constant org.opensearch.common.logging.SlowLogLevel.LOUD"
)]
#[case::a_scroll_shorter_than_the_default(
    "search.max_keep_alive",
    json!("4m"),
    "Default keep alive setting for request [search.default_keep_alive] should be smaller than max keep alive [{}], \
     was (5m > 4m)"
)]
#[case::a_point_shorter_than_the_default(
    "point_in_time.max_keep_alive",
    json!("90s"),
    "Default keep alive setting for request [search.default_keep_alive] should be smaller than max keep alive for \
     PIT [{}], was (5m > 1.5m)"
)]
#[case::refreshes_rarer_than_the_default(
    "cluster.minimum.index.refresh_interval",
    json!("6s"),
    "cluster minimum index refresh interval [6s] more than cluster default index refresh interval [1s]"
)]
#[case::fewer_shards_than_a_node(
    "cluster.routing.allocation.total_shards_limit",
    json!(5),
    "MaxShardPerCluster 5 should be greater than or equal to MaxShardPerNode 1000"
)]
#[tokio::test]
async fn values_that_make_no_sense_are_refused(
    #[case] name: &str,
    #[case] value: Value,
    #[case] reason: &str,
) {
    let settings = cluster_settings::lock().await;
    let body = json!({"persistent": {name: value}}).to_string();
    let answer = refused("PUT", "/_cluster/settings", Some(&body)).await;
    drop(settings);
    assert_eq!(answer, (400, KIND.to_owned(), reason.replace("{}", name)));
}

/// The reasons of the first shard that failed.
async fn failed(path: &str, body: &Value) -> (u16, String, String) {
    let (status, answer) = call("POST", path, Some(&body.to_string())).await;
    let reason = &answer["error"]["failed_shards"][0]["reason"];
    let text = |value: &Value| value["reason"].as_str().unwrap_or_default().to_owned();
    (status.as_u16(), text(reason), text(&reason["caused_by"]))
}

/// With the defaults: 32,000 signs and 200 brackets.
#[tokio::test]
async fn query_strings_have_a_size() {
    let name = unique_name("long-strings");
    assert!(put_index(&name, None).await.status().is_success());
    let path = format!("/{name}/_search");
    let search = |text: &str| json!({"query": {"query_string": {"query": text}}});
    let nested = |depth: usize| format!("{}a{}", "(".repeat(depth), ")".repeat(depth));

    let (fits, long) = ("a".repeat(32_000), "a".repeat(32_001));
    ok("POST", &path, Some(&search(&fits).to_string())).await;
    ok("POST", &path, Some(&search(&nested(200)).to_string())).await;
    let too_long = failed(&path, &search(&long)).await;
    let too_deep = failed(&path, &search(&nested(201))).await;

    delete_index_quietly(&name).await;
    assert_eq!(
        too_long,
        (
            400,
            format!("Failed to parse query [{long}]"),
            "Query string length exceeds max allowed length 32000 (search.query.max_query_string_length); actual \
             length: 32001"
                .to_owned()
        )
    );
    assert_eq!(
        too_deep,
        (
            400,
            format!("Failed to parse query [{}]", nested(201)),
            "Query string parenthesis nesting depth exceeds max allowed depth 200 \
             (search.query.max_query_nesting_depth); actual depth: 201"
                .to_owned()
        )
    );
}

/// The limit is more than the other tests need.
#[tokio::test]
async fn a_request_searches_only_so_many_shards() {
    const LIMIT: &str = "action.search.shard_count.limit";
    let name = unique_name("many-shards");
    let body = json!({"settings": {"number_of_shards": 61, "number_of_replicas": 0}});
    assert!(put_index(&name, Some(&body)).await.status().is_success());
    let settings = cluster_settings::lock().await;
    cluster_settings::set(LIMIT, &json!(60)).await;

    let search = refused("POST", &format!("/{name}/_search"), None).await;
    let count = refused("POST", &format!("/{name}/_count"), None).await;
    let routed = call("POST", &format!("/{name}/_search?routing=a"), None).await;

    cluster_settings::set(LIMIT, &Value::Null).await;
    drop(settings);
    delete_index_quietly(&name).await;
    let reason = "Trying to query 61 shards, which is over the limit of 60. This limit exists because querying many \
                  shards at the same time can make the job of the coordinating node very CPU and/or memory \
                  intensive. It is usually a better idea to have a smaller number of larger shards. Update \
                  [action.search.shard_count.limit] to a greater value if you really want to query that many shards \
                  at the same time.";
    let expected = (400, KIND.to_owned(), reason.to_owned());
    assert_eq!((search, count), (expected.clone(), expected));
    assert_eq!(routed.0, 200, "{}", routed.1);
}

/// The limit is more than the other tests need.
#[tokio::test]
async fn a_pipeline_has_only_so_many_processors() {
    const LIMIT: &str = "cluster.ingest.max_number_processors";
    let path = format!("/_ingest/pipeline/{}", unique_name("processors"));
    let set = json!({"set": {"field": "a", "value": 1}});
    // One of the 61 is in `on_failure`.
    let of =
        |more: usize| json!({"processors": vec![&set; more], "on_failure": [&set]}).to_string();
    let settings = cluster_settings::lock().await;
    cluster_settings::set(LIMIT, &json!(60)).await;

    let answer = refused("PUT", &path, Some(&of(60))).await;
    let fits = call("PUT", &path, Some(&of(59))).await;

    cluster_settings::set(LIMIT, &Value::Null).await;
    drop(settings);
    let _ = call("DELETE", &path, None).await;
    assert_eq!(
        answer,
        (
            500,
            "illegal_state_exception".to_owned(),
            "Cannot use more than the maximum processors allowed. Number of processors being configured is [61] which \
             exceeds the maximum allowed configuration of [60] processors."
                .to_owned()
        )
    );
    assert_eq!(fits.0, 200, "{}", fits.1);
}
