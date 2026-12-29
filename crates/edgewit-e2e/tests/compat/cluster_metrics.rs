//! Monitors of the state of clusters (ADR 0464).
//! <https://docs.opensearch.org/3.10/observing-your-data/alerting/per-cluster-metrics-monitors/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    alerting::created,
    call::{ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

const MONITORS: &str = "/_plugins/_alerting/monitors";
const INDEXES: &str = "/_plugins/_alerting/remote/indexes?indexes=";

/// It is off, so only `_execute` runs it.
fn monitor(uri: &Value, condition: &str) -> Value {
    json!({
        "type": "monitor",
        "name": "clusters",
        "monitor_type": "cluster_metrics_monitor",
        "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"uri": uri}],
        "triggers": [{"query_level_trigger": {
            "id": "T",
            "name": "bad",
            "severity": "1",
            "condition": {"script": {"source": condition, "lang": "painless"}},
            "actions": [],
        }}],
    })
}

/// Makes the monitor, runs it, and answers how its input is kept, what the run found and its alerts.
async fn run(uri: &Value, condition: &str) -> (Value, Value, Value) {
    let made = created("POST", MONITORS, &monitor(uri, condition)).await;
    let id = made["_id"].as_str().unwrap();
    let kept = ok("GET", &format!("{MONITORS}/{id}"), None).await;
    let ran = ok("POST", &format!("{MONITORS}/{id}/_execute"), None).await;
    let mut alerts = json!({});
    for _ in 0..50 {
        alerts = ok("GET", &format!("{MONITORS}/alerts?monitorId={id}"), None).await;
        if alerts["totalAlerts"] != json!(0) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    ok("DELETE", &format!("{MONITORS}/{id}"), None).await;
    let input = kept["monitor"]["inputs"][0]["uri"].clone();
    (input, ran, alerts["alerts"][0].take())
}

async fn cluster_name() -> String {
    let root = ok("GET", "/", None).await;
    root["cluster_name"].as_str().unwrap().to_owned()
}

/// An index with one document and a green shard.
async fn logs() -> String {
    let index = unique_name("cmetrics");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"n": {"type": "integer"}}},
    });
    assert!(put_index(&index, Some(&body)).await.status().is_success());
    created(
        "PUT",
        &format!("/{index}/_doc/1?refresh=true"),
        &json!({"n": 1}),
    )
    .await;
    index
}

#[rstest]
#[case::nothing(
    json!({}),
    "The uri.api_type field, uri.path field, or uri.uri field must be defined."
)]
#[case::type_alone(
    json!({"api_type": "CLUSTER_HEALTH"}),
    "The uri.api_type field, uri.path field, or uri.uri field must be defined."
)]
#[case::other_api(
    json!({"path": "_cat/nodes"}),
    "The API could not be determined from the provided URI."
)]
#[case::snapshots(json!({"path": "_cat/snapshots"}), "The API requires path parameters.")]
#[case::two_ways(
    json!({"path": "_cluster/stats", "url": "http://localhost:9200/_cluster/health"}),
    "The provided URL and URI fields form different URLs."
)]
#[case::host(
    json!({"url": "http://example.com:9200/_cluster/health"}),
    "Only host 'localhost' is supported."
)]
#[case::port(
    json!({"url": "http://localhost:9201/_cluster/health"}),
    "Only port '9200' is supported."
)]
#[case::no_port(
    json!({"url": "http://localhost/_cluster/health"}),
    "Only port '9200' is supported."
)]
#[case::scheme(
    json!({"url": "ftp://localhost:9200/_cluster/health"}),
    "Invalid URI constructed from the path and path_params inputs, or the url input."
)]
#[case::double_slash(
    json!({"path": "/_cluster/health/", "path_params": "/a"}),
    "Invalid URI constructed from the path and path_params inputs, or the url input."
)]
#[case::cluster(
    json!({"path": "_cluster/health", "clusters": ["a b"]}),
    "Cluster names are not valid."
)]
#[tokio::test]
async fn an_input_that_cannot_be_used_is_refused(#[case] uri: Value, #[case] reason: &str) {
    let body = monitor(&uri, "return true").to_string();
    assert_eq!(
        refused("POST", MONITORS, Some(&body)).await,
        (400, "alerting_exception".to_owned(), reason.to_owned())
    );
}

/// `INDEX` is an index with one shard.
#[rstest]
#[case::health("_cluster/health", "", "return ctx.results[0].number_of_nodes == 1")]
#[case::health_of_an_index(
    "_cluster/health",
    "INDEX",
    "return ctx.results[0].status == 'green' && ctx.results[0].active_shards == 1"
)]
#[case::stats("_cluster/stats", "", "return ctx.results[0].nodes.count.total == 1")]
#[case::settings(
    "_cluster/settings",
    "",
    "return ctx.results[0].containsKey('persistent')"
)]
#[case::nodes(
    "_nodes/stats",
    "",
    "for (node in ctx.results[0].nodes.values()) { if (node.indices.docs.count > 0) { return true } }"
)]
#[case::indices(
    "_cat/indices",
    "",
    "for (row in ctx.results[0].indices) { if (row.index == 'INDEX' && row.health == 'green') { return true } } return false"
)]
#[case::an_index(
    "_cat/indices",
    "INDEX",
    "return ctx.results[0].indices.size() == 1 && ctx.results[0].indices[0]['docs.count'] == '1'"
)]
#[case::missing_index("_cat/indices", "nope", "return ctx.results[0].indices.isEmpty()")]
#[case::shards(
    "_cat/shards",
    "INDEX",
    "def row = ctx.results[0].shards[0]; return row.primaryOrReplica == 'p' && row.state == 'STARTED'"
)]
#[case::recovery(
    "_cat/recovery",
    "INDEX",
    "return ctx.results[0]['INDEX'].shards.size() == 1"
)]
#[case::tasks(
    "_cat/tasks",
    "",
    "for (def task : ctx.results[0].tasks) { if (task.action.contains('monitor/tasks')) { return true } } return false"
)]
#[case::pending("_cat/pending_tasks", "", "return ctx.results[0].containsKey('tasks')")]
#[case::names(
    "_cluster/settings",
    "",
    "return ctx.results[0].keySet().contains('transient')"
)]
#[case::loops_in_loops(
    "_cat/shards",
    "INDEX",
    "for (kind in ctx.results[0].keySet()) { for (row in ctx.results[0][kind]) { if (row.index == 'INDEX') { return true } } } \
     return false"
)]
#[tokio::test]
async fn a_condition_sees_the_answer(
    #[case] path: &str,
    #[case] params: &str,
    #[case] condition: &str,
) {
    let index = logs().await;
    let params = params.replace("INDEX", &index);
    let uri = json!({"path": path, "path_params": params});
    let (_, ran, alert) = run(&uri, &condition.replace("INDEX", &index)).await;
    delete_index_quietly(&index).await;

    let name = cluster_name().await;
    let mut each = json!({});
    each[&name] = json!({"triggered": true});
    let expected = json!({"name": "bad", "triggered": true, "action_results": {}, "cluster_results": [each], "error": null});
    assert_eq!(ran["input_results"]["error"], Value::Null);
    assert_eq!(ran["trigger_results"]["T"], expected);
    assert_eq!(alert["state"], json!("ACTIVE"));
    assert_eq!(alert["clusters"], json!([name]));
}

#[rstest]
#[case::missing_index("_cat/shards", "nope", "no such index [nope]")]
#[case::missing_repository("_cat/snapshots", "norepo", "[norepo] missing")]
#[case::no_params("_nodes/stats", "jvm", "The API does not use path parameters.")]
#[case::signs(
    "_cluster/health",
    "a?b",
    "The provided path parameters contain invalid characters or spaces. Please omit: : \" + \\ | ? # > <  "
)]
#[tokio::test]
async fn an_input_without_an_answer_says_why(
    #[case] path: &str,
    #[case] params: &str,
    #[case] why: &str,
) {
    let uri = json!({"path": path, "path_params": params});
    let (_, ran, alert) = run(&uri, "return false").await;
    assert_eq!(
        ran["input_results"],
        json!({"results": [], "error": why, "ppl_query_results": [], "ppl_num_results": null})
    );
    assert_eq!(alert["state"], json!("ERROR"));
}

#[rstest]
#[case::path(json!({"path": "_cluster/health"}), "_cluster/health", "", "_cluster/health")]
#[case::params(
    json!({"path": "/_cat/shards", "path_params": "a,b"}), "/_cat/shards", "a,b", "_cat/shards/a,b"
)]
#[case::url(
    json!({"url": "http://localhost:9200/_cluster/stats"}), "/_cluster/stats", "", "_cluster/stats"
)]
#[case::url_with_params(
    json!({"url": "http://localhost:9200/_cluster/health/a", "api_type": "CLUSTER_STATS"}),
    "/_cluster/health", "a", "_cluster/health/a"
)]
#[tokio::test]
async fn an_input_is_kept_in_full(
    #[case] uri: Value,
    #[case] path: &str,
    #[case] params: &str,
    #[case] url: &str,
) {
    let made = created("POST", MONITORS, &monitor(&uri, "return false")).await;
    let id = made["_id"].as_str().unwrap();
    let kept = ok("GET", &format!("{MONITORS}/{id}"), None).await;
    ok("DELETE", &format!("{MONITORS}/{id}"), None).await;
    let mut input = kept["monitor"]["inputs"][0]["uri"].clone();
    assert!(input["api_type"].take().is_string());
    let url = format!("http://localhost:9200/{url}");
    let expected =
        json!({"api_type": null, "path": path, "path_params": params, "url": url, "clusters": []});
    assert_eq!(input, expected);
}

#[tokio::test]
async fn the_own_cluster_can_be_named() {
    let name = cluster_name().await;
    let uri = json!({"path": "_cluster/health", "clusters": [name]});
    let condition = "for (cluster in ctx.results[0].values()) { if (cluster.number_of_nodes == 1) { return true } }";
    let (input, ran, alert) = run(&uri, condition).await;
    assert_eq!(input["clusters"], json!([name]));
    let answer = &ran["input_results"]["results"][0][&name];
    assert_eq!(answer["cluster_name"], json!(name));
    assert_eq!(alert["clusters"], json!([name]));
}

#[tokio::test]
async fn an_unknown_cluster_has_no_answer() {
    let uri = json!({"path": "_cluster/health", "clusters": ["nobody"]});
    let (_, ran, alert) = run(&uri, "return true").await;
    assert_eq!(
        ran["input_results"]["error"],
        json!("no such remote cluster: [nobody]")
    );
    assert_eq!(ran["trigger_results"]["T"]["triggered"], json!(false));
    assert_eq!(ran["trigger_results"]["T"]["cluster_results"], json!([]));
    assert_eq!(
        (&alert["state"], alert.get("clusters")),
        (&json!("ERROR"), None)
    );
}

#[tokio::test]
async fn indices_are_listed_with_their_health() {
    let index = logs().await;
    let name = cluster_name().await;
    let mut found = ok("GET", &format!("{INDEXES}{index},nobody:x,nope-*"), None).await;
    let mapped = format!("{INDEXES}{index}*&include_mappings=true");
    let mut mapped = ok("GET", &mapped, None).await;
    let nothing = ok("GET", &format!("{INDEXES}nope-*"), None).await;
    delete_index_quietly(&index).await;

    let shown = |found: &mut Value, mappings: Value| {
        assert!(found[&name]["latency"].take().is_u64());
        let mut indexes = json!({});
        indexes[&index] = json!({"name": index, "health": "GREEN", "mappings": mappings});
        assert_eq!(
            found[&name],
            json!({"cluster": name, "health": "GREEN", "hub_cluster": true, "latency": null, "indexes": indexes})
        );
    };
    shown(&mut found, json!({}));
    shown(
        &mut mapped,
        json!({"properties": {"n": {"type": "integer"}}}),
    );
    assert_eq!(nothing, json!({}));
}

#[rstest]
#[case::empty("")]
#[case::upper_case("Logs")]
#[case::no_index("west:")]
#[tokio::test]
async fn names_that_no_index_can_have_are_refused(#[case] names: &str) {
    assert_eq!(
        refused("GET", &format!("{INDEXES}{names}"), None).await,
        (
            400,
            "alerting_exception".to_owned(),
            "Indexes includes an invalid pattern.".to_owned()
        )
    );
}
