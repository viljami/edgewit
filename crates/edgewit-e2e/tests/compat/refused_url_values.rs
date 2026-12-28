//! Values of URL parameters that OpenSearch refuses, also of those that change nothing (ADR 0443), and what a request
//! for the cluster's health waits for.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-health/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// A body that the request `method` of `path` takes.
fn body(method: &str, path: &str) -> Option<&'static str> {
    let bodies = [
        ("_alias/", None),
        ("_clone", None),
        ("_component_template", Some(r#"{"template": {}}"#)),
        (
            "_index_template",
            Some(r#"{"index_patterns": ["refused-x-*"]}"#),
        ),
        (
            "_reindex",
            Some(r#"{"source": {"index": "INDEX"}, "dest": {"index": "INDEX-r"}}"#),
        ),
        ("", Some(r#"{"query": {"match_all": {}}}"#)),
    ];
    let known = bodies.iter().find(|(part, _)| path.contains(part));
    known
        .and_then(|(_, body)| *body)
        .filter(|_| !matches!(method, "GET" | "HEAD"))
}

/// Reads of indices, templates and the cluster.
const READS: &[&str] = &[
    "GET /_cat/allocation?timeout=x",
    "GET /_cat/nodes?timeout=x",
    "GET /_cat/nodeattrs?timeout=x",
    "GET /_cat/plugins?timeout=x",
    "GET /_cat/thread_pool/search?timeout=x",
    "GET /_cat/recovery/INDEX?timeout=x",
    "GET /_cat/recovery/INDEX?detailed=x",
    "GET /_cat/recovery/INDEX?master_timeout=1s",
    "GET /_cat/segment_replication/INDEX?timeout=x",
    "GET /_cat/segment_replication/INDEX?shards=a",
    "GET /_component_template?local=x",
    "GET /_index_template?local=x",
    "GET /_template?local=x",
    "GET /INDEX/_alias?local=x",
    "HEAD /INDEX?flat_settings=x",
    "HEAD /INDEX?include_defaults=x",
    "GET /_cluster/settings?timeout=1s",
    "GET /_cluster/state/version?allow_no_indices=x",
    "GET /_cluster/state/version?ignore_unavailable=x",
    "GET /_cluster/state/metadata/INDEX?flat_settings=x",
    "GET /_cluster/state/version?local=x",
    "GET /_cluster/state/version?pretty=x",
    "GET /_cluster/state/version?wait_for_metadata_version=x",
    "GET /_cluster/state/version?wait_for_timeout=x",
    "GET /_cluster/decommission/awareness/zone/_status?master_timeout=1s",
    "GET /_nodes/hot_threads?pretty=x",
    "GET /_nodes/stats?timeout=x",
    "GET /_nodes/_local/stats?include_segment_file_sizes=x",
    "GET /INDEX/_stats?forbid_closed_indices=x",
    "GET /INDEX/_stats?include_segment_file_sizes=x",
    "GET /INDEX/_stats?include_unloaded_segments=x",
    "GET /INDEX/_stats?level=x",
    "GET /_search/pipeline?master_timeout=1s",
    "GET /_search/point_in_time/_all?timeout=1s",
    "GET /_search/point_in_time/_all?master_timeout=1s",
    "GET /_snapshot?timeout=1s",
    "GET /_snapshot?local=x",
];

/// Changes, none of which is carried out.
const CHANGES: &[&str] = &[
    "POST /_aliases?timeout=x",
    "PUT /INDEX/_alias/INDEX-a?timeout=x",
    "DELETE /INDEX/_alias/INDEX-a?timeout=x",
    "DELETE /INDEX?timeout=x",
    "PUT /INDEX/_block/write?timeout=x",
    "POST /INDEX/_open?timeout=x",
    "POST /INDEX/_open?wait_for_active_shards=a",
    "POST /INDEX/_open?wait_for_active_shards=-1",
    "POST /INDEX/_cache/clear?fielddata=x",
    "POST /INDEX/_cache/clear?file=x",
    "POST /INDEX/_cache/clear?query=x",
    "POST /INDEX/_cache/clear?request=x",
    "POST /INDEX/_flush?force=x",
    "POST /INDEX/_flush?wait_if_ongoing=x",
    "POST /INDEX/_forcemerge?flush=x",
    "POST /INDEX/_forcemerge?only_expunge_deletes=x",
    "POST /INDEX/_forcemerge?primary_only=x",
    "POST /INDEX/_forcemerge?wait_for_completion=x",
    "PUT /INDEX/_doc/1?wait_for_active_shards=ALL",
    "PUT /INDEX/_doc/1?wait_for_active_shards=index-setting",
    "PUT /INDEX/_clone/INDEX-b?task_execution_timeout=1s",
    "POST /_cluster/reroute?timeout=x",
    "PUT /_component_template/INDEX?timeout=1s",
    "DELETE /_component_template/INDEX?timeout=1s",
    "PUT /_index_template/INDEX?timeout=1s",
    "DELETE /_index_template/INDEX?timeout=1s",
    "PUT /_data_stream/INDEX?master_timeout=1s",
    "DELETE /_data_stream/INDEX?cluster_manager_timeout=1s",
    "DELETE /_ingest/pipeline/INDEX?timeout=x",
    "PUT /_ingest/pipeline/INDEX?timeout=x",
    "POST /_ingest/pipeline/_simulate?master_timeout=1s",
    "PUT /_search/pipeline/INDEX?master_timeout=1s",
    "PUT /_snapshot/INDEX?timeout=x",
    "PUT /_snapshot/INDEX?verify=x",
    "DELETE /_snapshot/INDEX?timeout=x",
    "POST /_tasks/n:1/_cancel?nodes=a",
    "POST /_tasks/n:1/_cancel?parent_task_id=a",
    "POST /_tasks/_cancel?parent_task_id=a:b",
];

/// Searches and requests by query.
const SEARCHES: &[&str] = &[
    "POST /INDEX/_search?df=a",
    "POST /INDEX/_search?analyzer=a&lenient=true",
    "POST /INDEX/_count?default_operator=AND",
    "POST /INDEX/_count?q=a",
    "POST /INDEX/_explain/1?analyze_wildcard=true",
    "POST /INDEX/_search/template?timeout=x",
    "POST /INDEX/_search/template?explain=x",
    "POST /INDEX/_delete_by_query?scroll=x",
    "POST /INDEX/_delete_by_query?slices=x",
    "POST /INDEX/_delete_by_query?slices=0",
    "POST /INDEX/_update_by_query?timeout=x",
    "POST /INDEX/_update_by_query?wait_for_active_shards=a",
    "POST /_reindex?slices=-1",
    "POST /_reindex?scroll=x",
    "POST /_reindex?timeout=x",
    "POST /_reindex?wait_for_active_shards=a",
];

/// Help for a table takes nothing but what shapes one.
const HELP: &[&str] = &[
    "GET /_cat/aliases/a?help",
    "GET /_cat/allocation/a?help",
    "GET /_cat/count/a?help",
    "GET /_cat/fielddata/a?help",
    "GET /_cat/indices/a?help",
    "GET /_cat/recovery/a?help",
    "GET /_cat/segment_replication/a?help",
    "GET /_cat/segments/a?help",
    "GET /_cat/shards/a?help",
    "GET /_cat/snapshots/a?help",
    "GET /_cat/templates/a?help",
    "GET /_cat/nodes?help&full_id=true",
    "GET /_cat/repositories?help&local=true",
    "GET /_cat/recovery?help&active_only",
];

/// What the cluster's health does not wait for.
const HEALTH: &[&str] = &[
    "GET /_cluster/health?wait_for_active_shards=a",
    "GET /_cluster/health?wait_for_active_shards=-1",
    "GET /_cluster/health?wait_for_events=x",
    "GET /_cluster/health?wait_for_events=",
    "GET /_cluster/health?wait_for_no_initializing_shards=x",
    "GET /_cluster/health?wait_for_nodes=a",
    "GET /_cluster/health?wait_for_nodes=ge(x)",
];

#[rstest]
#[case::reads("refused_reads", READS)]
#[case::changes("refused_changes", CHANGES)]
#[case::searches("refused_searches", SEARCHES)]
#[case::help("refused_help", HELP)]
#[case::health("refused_health", HEALTH)]
#[tokio::test]
async fn values_that_do_not_fit_are_refused(#[case] snapshot: &str, #[case] requests: &[&str]) {
    let index = unique_name("refused");
    put_index(&index, None).await;

    let mut answers = Vec::new();
    for request in requests {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let body = body(method, path).map(|body| body.replace("INDEX", &index));
        let path = path.replace("INDEX", &index);
        let (status, answer) = call(method, &path, body.as_deref()).await;
        let error = &answer["error"];
        let text = |part: &Value| part.as_str().unwrap_or_default().replace(&index, "INDEX");
        answers.push(format!(
            "{request} -> {} {}: {}",
            status.as_u16(),
            text(&error["type"]),
            text(&error["reason"])
        ));
    }

    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(snapshot, answers);
}

#[rstest]
#[case::its_nodes("wait_for_nodes=1", false)]
#[case::enough_nodes("wait_for_nodes=ge(1)", false)]
#[case::more_nodes("wait_for_nodes=%3E1", true)]
#[case::two_nodes("wait_for_nodes=2", true)]
#[case::one_copy("wait_for_active_shards=1", false)]
#[case::two_copies("wait_for_active_shards=2", true)]
#[case::every_copy("wait_for_active_shards=all", true)]
#[case::nothing_starts("wait_for_no_initializing_shards=true", false)]
#[tokio::test]
async fn health_waits_for_nodes_and_copies(#[case] wait: &str, #[case] late: bool) {
    let index = unique_name("waits");
    put_index(
        &index,
        Some(&json!({"settings": {"number_of_replicas": 1}})),
    )
    .await;

    let path = format!("/_cluster/health/{index}?timeout=100ms&{wait}");
    let (status, answer) = call("GET", &path, None).await;

    delete_index_quietly(&index).await;
    assert_eq!(status.as_u16(), if late { 408 } else { 200 });
    assert_eq!(answer["timed_out"], late);
}

#[tokio::test]
async fn a_simulated_template_may_have_to_be_new() {
    let name = unique_name("simulated");
    let template = json!({"index_patterns": [format!("{name}-*")]}).to_string();
    let path = format!("/_index_template/_simulate/{name}?create=true");

    let before = call("POST", &path, Some(&template)).await;
    ok("PUT", &format!("/_index_template/{name}"), Some(&template)).await;
    let (status, after) = call("POST", &path, Some(&template)).await;

    ok("DELETE", &format!("/_index_template/{name}"), None).await;
    assert_eq!(before.0.as_u16(), 200);
    assert_eq!(status.as_u16(), 400);
    let reason = format!("index template [{name}] already exists");
    assert_eq!(after["error"]["reason"], reason);
}
