use rstest::rstest;
use serde_json::{Value, json};

use super::{Metrics, is_asked};
use crate::Refusal;

fn metrics(uri: &Value) -> Result<Metrics, Refusal> {
    Metrics::parse(uri.as_object().unwrap())
}

/// The refusals are OpenSearch 3.10.1's.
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
#[case::snapshots_of_nothing(
    json!({"path": "_cat/snapshots"}),
    "The API requires path parameters."
)]
#[case::two_ways(
    json!({"path": "_cluster/stats", "url": "http://localhost:9200/_cluster/health"}),
    "The provided URL and URI fields form different URLs."
)]
#[case::other_host(
    json!({"url": "http://example.com:9200/_cluster/health"}),
    "Only host 'localhost' is supported."
)]
#[case::other_port(
    json!({"url": "http://localhost:9201/_cluster/health"}),
    "Only port '9200' is supported."
)]
#[case::no_port(
    json!({"url": "http://localhost/_cluster/health"}),
    "Only port '9200' is supported."
)]
#[case::other_scheme(
    json!({"url": "ftp://localhost:9200/_cluster/health"}),
    "Invalid URI constructed from the path and path_params inputs, or the url input."
)]
#[case::no_scheme(
    json!({"url": "_cluster/health"}),
    "Invalid URI constructed from the path and path_params inputs, or the url input."
)]
#[case::no_host(
    json!({"url": "http:///_cluster/health"}),
    "Invalid URI constructed from the path and path_params inputs, or the url input."
)]
#[case::double_slash(
    json!({"path": "/_cluster/health/", "path_params": "/a"}),
    "Invalid URI constructed from the path and path_params inputs, or the url input."
)]
#[case::cluster_with_a_space(
    json!({"path": "_cluster/health", "clusters": ["a b"]}),
    "Cluster names are not valid."
)]
#[case::cluster_without_a_name(
    json!({"path": "_cluster/health", "clusters": ["west", ""]}),
    "Cluster names are not valid."
)]
#[case::cluster_with_a_minus(
    json!({"path": "_cluster/health", "clusters": ["-west"]}),
    "Cluster names are not valid."
)]
#[case::cluster_with_dots(
    json!({"path": "_cluster/health", "clusters": ["a..b"]}),
    "Cluster names are not valid."
)]
fn an_input_that_cannot_be_used_is_refused(#[case] uri: Value, #[case] reason: &str) {
    assert_eq!(metrics(&uri), Err(Refusal::bad(reason)));
}

#[rstest]
#[case::path(
    json!({"path": "_cluster/health"}),
    json!({"api_type": "CLUSTER_HEALTH", "path": "_cluster/health", "path_params": "",
        "url": "http://localhost:9200/_cluster/health", "clusters": []})
)]
#[case::params(
    json!({"path": "/_cat/shards", "path_params": "a,b/", "clusters": ["west", "east"]}),
    json!({"api_type": "CAT_SHARDS", "path": "/_cat/shards", "path_params": "a,b/",
        "url": "http://localhost:9200/_cat/shards/a,b/", "clusters": ["west", "east"]})
)]
#[case::url(
    json!({"url": "https://LOCALHOST:9200/_cluster/health/logs?level=shards", "api_type": "CLUSTER_STATS"}),
    json!({"api_type": "CLUSTER_HEALTH", "path": "/_cluster/health", "path_params": "logs",
        "url": "http://localhost:9200/_cluster/health/logs", "clusters": []})
)]
#[case::both(
    json!({"path": "_cluster/health", "path_params": "a", "url": "http://localhost:9200/_cluster/health/a"}),
    json!({"api_type": "CLUSTER_HEALTH", "path": "_cluster/health", "path_params": "a",
        "url": "http://localhost:9200/_cluster/health/a", "clusters": []})
)]
fn an_input_is_shown_as_it_is_kept(#[case] uri: Value, #[case] expected: Value) {
    let read = metrics(&uri).unwrap();
    assert_eq!(read.render(), json!({"uri": expected}));
    assert_eq!(metrics(&expected), Ok(read));
}

#[rstest]
#[case::health("_cluster/health", "", "/_cluster/health")]
#[case::health_of_indices("_cluster/health", "a,b", "/_cluster/health/a,b")]
#[case::stats("_cluster/stats", "", "/_cluster/stats")]
#[case::stats_of_nodes("_cluster/stats", "n1", "/_cluster/stats/nodes/n1")]
#[case::settings("_cluster/settings", "", "/_cluster/settings")]
#[case::nodes("_nodes/stats", "", "/_nodes/stats")]
#[case::indices("_cat/indices", "", "/_cat/indices?format=json&h=*")]
#[case::some_indices("_cat/indices", "/a/", "/_cat/indices/a?format=json&h=*")]
#[case::shards("_cat/shards", "a", "/_cat/shards/a?format=json&h=*")]
#[case::tasks("_cat/tasks", "", "/_tasks?group_by=none")]
#[case::pending("_cat/pending_tasks", "", "/_cluster/pending_tasks")]
#[case::recovery("_cat/recovery", "", "/_recovery")]
#[case::recovery_of_indices("_cat/recovery", "a", "/a/_recovery")]
#[case::snapshots("_cat/snapshots", "backup", "/_snapshot/backup/_all")]
fn each_api_has_its_request(#[case] path: &str, #[case] params: &str, #[case] expected: &str) {
    let read = metrics(&json!({"path": path, "path_params": params})).unwrap();
    assert_eq!(read.request().as_deref(), Ok(expected));
    assert!(is_asked(expected));
}

#[rstest]
#[case::space("_cluster/health", "a b")]
#[case::question_mark("_cluster/health", "a?b")]
#[case::hash("_cat/shards", "a#b")]
fn params_with_other_signs_fail_the_run(#[case] path: &str, #[case] params: &str) {
    let read = metrics(&json!({"path": path, "path_params": params})).unwrap();
    let why = "The provided path parameters contain invalid characters or spaces. Please omit: \
               : \" + \\ | ? # > <  ";
    assert_eq!(read.request(), Err(why.to_owned()));
}

#[rstest]
#[case::settings("_cluster/settings")]
#[case::nodes("_nodes/stats")]
#[case::pending("_cat/pending_tasks")]
#[case::tasks("_cat/tasks")]
fn params_that_an_api_has_no_use_for_fail_the_run(#[case] path: &str) {
    let read = metrics(&json!({"path": path, "path_params": "x"})).unwrap();
    let why = "The API does not use path parameters.";
    assert_eq!(read.request(), Err(why.to_owned()));
}

#[rstest]
#[case::search("/logs/_search")]
#[case::root("/")]
#[case::stats_of_a_node("/_nodes/n1/stats")]
#[case::above("/_cluster/../logs/_search")]
#[case::hidden_by_a_query("/logs/_search?/_recovery")]
fn another_cluster_answers_nothing_else(#[case] path: &str) {
    assert!(!is_asked(path));
}

#[test]
fn rows_get_a_name_and_kinds_theirs() {
    let of = |path: &str| metrics(&json!({"path": path})).unwrap();
    let rows = json!([{"index": "a", "prirep": "p"}, {"index": "b"}]);
    assert_eq!(
        of("_cat/shards").result(rows),
        json!({"shards": [{"index": "a", "primaryOrReplica": "p"}, {"index": "b"}]})
    );
    assert_eq!(
        of("_cat/indices").result(json!([{"index": "a"}])),
        json!({"indices": [{"index": "a"}]})
    );
    assert_eq!(
        of("_cluster/health").result(json!({"status": "red"})),
        json!({"status": "red"})
    );
    assert!(of("_cat/indices").may_be_missing());
    assert!(!of("_cat/shards").may_be_missing());
}

#[rstest]
#[case::none_named(json!([]), false)]
#[case::its_own(json!(["home"]), false)]
#[case::another(json!(["west"]), true)]
#[case::both(json!(["home", "west"]), true)]
fn a_monitor_asks_others_when_it_names_them(#[case] clusters: Value, #[case] asks: bool) {
    let asked = metrics(&json!({"path": "_cluster/health", "clusters": clusters})).unwrap();
    assert_eq!(asked.asks_others("home"), asks);
}
