//! `GET /_edgewit/openapi.json` and `GET /_edgewit/docs` served in-process by `edgewit::app(catalog)` (T-007, ADR 0004).

mod common;

use std::collections::BTreeSet;

use axum::http::{
    Method, StatusCode,
    header::{ALLOW, CONTENT_TYPE},
};
use axum_test::TestResponse;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

/// The HTTP methods an `OpenAPI` path item may list. Other keys (`summary`, `parameters`, …) are not methods.
const METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

const DOCS_PATH: &str = "/_edgewit/docs";
const OPENAPI_PATH: &str = "/_edgewit/openapi.json";

fn content_type(response: &TestResponse) -> String {
    response
        .maybe_header(CONTENT_TYPE)
        .map(|value| value.to_str().unwrap().to_owned())
        .unwrap_or_default()
}

fn methods_of(path_item: &Value) -> BTreeSet<&str> {
    path_item
        .as_object()
        .unwrap_or_else(|| panic!("path item is not an object: {path_item}"))
        .keys()
        .map(String::as_str)
        .filter(|key| METHODS.contains(key))
        .collect()
}

#[rstest]
#[tokio::test]
async fn t001_ac25_openapi_lists_exactly_the_routes(server: AppServer) {
    let response = server.get(OPENAPI_PATH).await;

    assert_eq!(response.status_code(), StatusCode::OK);
    let content_type = content_type(&response);
    assert!(
        content_type.starts_with("application/json"),
        "Content-Type was {content_type:?}"
    );
    let body: Value = response.json();
    let version = body["openapi"].as_str().unwrap_or_default();
    assert!(
        version.starts_with("3.1"),
        "openapi was {:?}",
        body["openapi"]
    );

    let paths = body["paths"]
        .as_object()
        .unwrap_or_else(|| panic!("paths is not an object in {body}"));
    let listed: BTreeSet<&str> = paths.keys().map(String::as_str).collect();
    assert_eq!(
        listed,
        BTreeSet::from([
            "/",
            "/_cluster/allocation/explain",
            "/_cluster/health",
            "/_cluster/reroute",
            "/_cluster/pending_tasks",
            "/_remote/info",
            "/_remotestore/_restore",
            "/_remotestore/stats/{index}",
            "/_remotestore/stats/{index}/{shard}",
            "/_plugins/_replication/{index}/_start",
            "/_plugins/_replication/{index}/_pause",
            "/_plugins/_replication/{index}/_resume",
            "/_plugins/_replication/{index}/_stop",
            "/_plugins/_replication/{index}/_status",
            "/_plugins/_replication/_autofollow",
            "/_plugins/_replication/autofollow_stats",
            "/_plugins/_replication/follower_stats",
            "/_plugins/_replication/leader_stats",
            "/_cluster/health/{index}",
            "/_prometheus/metrics",
            "/{index}",
            "/{index}/_mapping",
            "/{index}/_settings",
            "/{index}/_settings/{name}",
            "/_field_caps",
            "/{index}/_field_caps",
            "/_analyze",
            "/{index}/_analyze",
            "/_validate/query",
            "/{index}/_validate/query",
            "/{index}/_explain/{id}",
            "/_plugins/_sql",
            "/_plugins/_ppl",
            "/_plugins/_sql/close",
            "/{index}/_doc",
            "/{index}/_doc/{id}",
            "/{index}/_create/{id}",
            "/{index}/_update/{id}",
            "/{index}/_delete_by_query",
            "/{index}/_update_by_query",
            "/_reindex",
            "/_tasks",
            "/_tasks/{task_id}",
            "/_tasks/_cancel",
            "/_tasks/{task_id}/_cancel",
            "/_ingest/pipeline",
            "/_ingest/pipeline/{id}",
            "/_ingest/pipeline/{id}/_simulate",
            "/_ingest/pipeline/_simulate",
            "/_ingest/processor/grok",
            "/_snapshot",
            "/_snapshot/{repository}",
            "/_snapshot/{repository}/{snapshot}",
            "/_snapshot/{repository}/{snapshot}/_restore",
            "/_snapshot/{repository}/_cleanup",
            "/_snapshot/{repository}/_verify",
            "/_snapshot/{repository}/_status",
            "/_snapshot/_status",
            "/_snapshot/{repository}/{snapshot}/_status",
            "/_snapshot/{repository}/{snapshot}/_clone/{target}",
            "/_refresh",
            "/{index}/_refresh",
            "/_bulk",
            "/{index}/_bulk",
            "/{index}/_search",
            "/{index}/_count",
            "/_search",
            "/_count",
            "/_component_template",
            "/_component_template/{name}",
            "/_synonyms",
            "/_synonyms/{set}",
            "/_synonyms/{set}/{rule}",
            "/{index}/_close",
            "/{index}/_open",
            "/{index}/_block/{block}",
            "/{index}/_scale",
            "/{index}/_clone/{target}",
            "/{index}/_split/{target}",
            "/{index}/_shrink/{target}",
            "/_flush",
            "/{index}/_flush",
            "/_forcemerge",
            "/{index}/_forcemerge",
            "/_cache/clear",
            "/{index}/_cache/clear",
            "/_search/scroll",
            "/_search/scroll/{scroll_id}",
            "/{index}/_search/point_in_time",
            "/_search/point_in_time",
            "/_search/point_in_time/_all",
            "/_msearch",
            "/{index}/_msearch",
            "/_stats",
            "/_stats/{metric}",
            "/{index}/_stats",
            "/{index}/_stats/{metric}",
            "/_cat/indices",
            "/_cat/indices/{index}",
            "/_cat/health",
            "/_cat/nodes",
            "/_cat/shards",
            "/_cat/shards/{index}",
            "/_cat/count",
            "/_cat/count/{index}",
            "/_cat/templates",
            "/_cat/templates/{name}",
            "/_cat/plugins",
            "/_cat/master",
            "/_cat/cluster_manager",
            "/_cat/pending_tasks",
            "/_cat/thread_pool",
            "/_cat/allocation",
            "/_cat/allocation/{nodes}",
            "/_cat/nodeattrs",
            "/_cat/fielddata",
            "/_cat/fielddata/{fields}",
            "/_cat/repositories",
            "/_cat/snapshots",
            "/_cat/snapshots/{repository}",
            "/_cat/segments",
            "/_cat/segments/{index}",
            "/_cat/segment_replication",
            "/_cat/segment_replication/{index}",
            "/_cat/recovery",
            "/_cat/recovery/{index}",
            "/_recovery",
            "/{index}/_recovery",
            "/_mapping",
            "/_template",
            "/_template/{name}",
            "/_resolve/index/{name}",
            "/_cat/aliases",
            "/_cat/aliases/{alias}",
            "/_cluster/settings",
            "/_cluster/stats",
            "/_cluster/stats/nodes/{node_id}",
            "/_cluster/stats/{metric}/nodes/{node_id}",
            "/_cluster/stats/{metric}/{index_metric}/nodes/{node_id}",
            "/_cluster/state",
            "/_cluster/state/{metric}",
            "/_cluster/state/{metric}/{index}",
            "/_cluster/voting_config_exclusions",
            "/_nodes",
            "/_nodes/{target}",
            "/_nodes/{node_id}/{metric}",
            "/_nodes/stats",
            "/_nodes/stats/{metric}",
            "/_nodes/stats/{metric}/{index_metric}",
            "/_nodes/{node_id}/stats",
            "/_nodes/{node_id}/stats/{metric}",
            "/_nodes/{node_id}/stats/{metric}/{index_metric}",
            "/_mget",
            "/{index}/_mget",
            "/_index_template",
            "/_index_template/{name}",
            "/_data_stream",
            "/_data_stream/{name}",
            "/_data_stream/_stats",
            "/_data_stream/{name}/_stats",
            "/{alias}/_rollover",
            "/{alias}/_rollover/{new_index}",
            "/_aliases",
            "/{index}/_alias/{name}",
            "/_alias",
            "/_alias/{name}",
            "/{index}/_alias",
            "/_plugins/_rollup/jobs",
            "/_plugins/_rollup/jobs/{id}",
            "/_plugins/_rollup/jobs/{id}/_start",
            "/_plugins/_rollup/jobs/{id}/_stop",
            "/_plugins/_rollup/jobs/{id}/_explain",
            "/_plugins/_sm/policies",
            "/_plugins/_sm/policies/{name}",
            "/_plugins/_sm/policies/{name}/_start",
            "/_plugins/_sm/policies/{name}/_stop",
            "/_plugins/_sm/policies/{names}/_explain",
            "/_plugins/_ism/policies",
            "/_plugins/_ism/policies/{id}",
            "/_plugins/_ism/add/{index}",
            "/_plugins/_ism/remove/{index}",
            "/_plugins/_ism/explain",
            "/_plugins/_ism/explain/{index}",
            "/_edgewit/{index}/_changes",
            "/_edgewit/_forward",
            "/_edgewit/_forward/{name}",
            "/_edgewit/_forward/{name}/_pause",
            "/_edgewit/_forward/{name}/_resume",
            "/_plugins/_alerting/monitors",
            "/_plugins/_alerting/monitors/_search",
            "/_plugins/_alerting/monitors/_execute",
            "/_plugins/_alerting/monitors/alerts",
            "/_plugins/_alerting/monitors/{id}",
            "/_plugins/_alerting/monitors/{id}/_execute",
            "/_plugins/_alerting/monitors/{id}/_acknowledge/alerts",
            "/_plugins/_alerting/stats",
            "/_plugins/_notifications/configs",
            "/_plugins/_notifications/configs/{id}",
            "/_plugins/_notifications/features",
            "/_plugins/_notifications/channels",
            "/_plugins/_notifications/feature/test/{id}",
            OPENAPI_PATH,
            DOCS_PATH
        ])
    );
    for (path, expected) in [
        ("/", &["get", "head"][..]),
        ("/_cluster/allocation/explain", &["get", "post"][..]),
        ("/_cluster/health", &["get"][..]),
        ("/_cluster/reroute", &["post"][..]),
        ("/_cluster/pending_tasks", &["get"][..]),
        ("/_remote/info", &["get"][..]),
        ("/_plugins/_replication/{index}/_start", &["put"][..]),
        ("/_plugins/_replication/{index}/_pause", &["post"][..]),
        ("/_plugins/_replication/{index}/_resume", &["post"][..]),
        ("/_plugins/_replication/{index}/_stop", &["post"][..]),
        ("/_plugins/_replication/{index}/_status", &["get"][..]),
        (
            "/_plugins/_replication/_autofollow",
            &["post", "delete"][..],
        ),
        ("/_plugins/_replication/autofollow_stats", &["get"][..]),
        ("/_plugins/_replication/follower_stats", &["get"][..]),
        ("/_plugins/_replication/leader_stats", &["get"][..]),
        ("/_prometheus/metrics", &["get"][..]),
        ("/{index}", &["delete", "get", "head", "put"][..]),
        ("/{index}/_mapping", &["get", "put"][..]),
        ("/{index}/_settings", &["get", "put"][..]),
        ("/{index}/_settings/{name}", &["get"][..]),
        ("/_field_caps", &["get", "post"][..]),
        ("/{index}/_field_caps", &["get", "post"][..]),
        ("/_analyze", &["get", "post"][..]),
        ("/{index}/_analyze", &["get", "post"][..]),
        ("/_validate/query", &["get", "post"][..]),
        ("/{index}/_validate/query", &["get", "post"][..]),
        ("/{index}/_explain/{id}", &["get", "post"][..]),
        ("/_plugins/_sql", &["get", "post"][..]),
        ("/_plugins/_ppl", &["post"][..]),
        ("/_plugins/_sql/close", &["post"][..]),
        ("/{index}/_doc", &["post"][..]),
        (
            "/{index}/_doc/{id}",
            &["delete", "get", "head", "post", "put"][..],
        ),
        ("/{index}/_create/{id}", &["post", "put"][..]),
        ("/{index}/_update/{id}", &["post"][..]),
        ("/{index}/_delete_by_query", &["post"][..]),
        ("/{index}/_update_by_query", &["post"][..]),
        ("/_reindex", &["post"][..]),
        ("/_tasks", &["get"][..]),
        ("/_tasks/{task_id}", &["get"][..]),
        ("/_tasks/_cancel", &["post"][..]),
        ("/_tasks/{task_id}/_cancel", &["post"][..]),
        ("/_ingest/pipeline", &["get"][..]),
        ("/_ingest/pipeline/{id}", &["delete", "get", "put"][..]),
        ("/_ingest/pipeline/{id}/_simulate", &["get", "post"][..]),
        ("/_ingest/pipeline/_simulate", &["get", "post"][..]),
        ("/_ingest/processor/grok", &["get"][..]),
        ("/_snapshot", &["get"][..]),
        (
            "/_snapshot/{repository}",
            &["delete", "get", "post", "put"][..],
        ),
        (
            "/_snapshot/{repository}/{snapshot}",
            &["delete", "get", "post", "put"][..],
        ),
        ("/_snapshot/{repository}/{snapshot}/_restore", &["post"][..]),
        ("/_remotestore/_restore", &["post"][..]),
        ("/_remotestore/stats/{index}", &["get"][..]),
        ("/_remotestore/stats/{index}/{shard}", &["get"][..]),
        ("/{index}/_refresh", &["get", "post"][..]),
        ("/_bulk", &["post", "put"][..]),
        ("/{index}/_bulk", &["post", "put"][..]),
        ("/{index}/_search", &["get", "post"][..]),
        ("/{index}/_count", &["get", "post"][..]),
        ("/_search", &["get", "post"][..]),
        ("/_component_template", &["get"][..]),
        (
            "/_component_template/{name}",
            &["delete", "get", "head", "post", "put"][..],
        ),
        ("/_template", &["get"][..]),
        (
            "/_template/{name}",
            &["delete", "get", "head", "post", "put"][..],
        ),
        ("/_synonyms", &["get"][..]),
        ("/_synonyms/{set}", &["delete", "get", "put"][..]),
        ("/_synonyms/{set}/{rule}", &["delete", "get", "put"][..]),
        ("/{index}/_close", &["post"][..]),
        ("/{index}/_open", &["post"][..]),
        ("/{index}/_block/{block}", &["put"][..]),
        ("/{index}/_scale", &["post"][..]),
        ("/{index}/_clone/{target}", &["post", "put"][..]),
        ("/{index}/_split/{target}", &["post", "put"][..]),
        ("/{index}/_shrink/{target}", &["post", "put"][..]),
        ("/_flush", &["get", "post"][..]),
        ("/{index}/_flush", &["get", "post"][..]),
        ("/_forcemerge", &["post"][..]),
        ("/{index}/_forcemerge", &["post"][..]),
        ("/_cache/clear", &["post"][..]),
        ("/{index}/_cache/clear", &["post"][..]),
        ("/_count", &["get", "post"][..]),
        ("/_search/scroll", &["delete", "get", "post"][..]),
        (
            "/_search/scroll/{scroll_id}",
            &["delete", "get", "post"][..],
        ),
        ("/{index}/_search/point_in_time", &["post"][..]),
        ("/_search/point_in_time", &["delete"][..]),
        ("/_search/point_in_time/_all", &["delete", "get"][..]),
        ("/_msearch", &["get", "post"][..]),
        ("/{index}/_msearch", &["get", "post"][..]),
        ("/_cluster/settings", &["get", "put"][..]),
        (
            "/_cluster/voting_config_exclusions",
            &["delete", "post"][..],
        ),
        ("/_mget", &["get", "post"][..]),
        ("/{index}/_mget", &["get", "post"][..]),
        ("/_stats", &["get"][..]),
        ("/_stats/{metric}", &["get"][..]),
        ("/{index}/_stats", &["get"][..]),
        ("/{index}/_stats/{metric}", &["get"][..]),
        ("/_cat/indices", &["get"][..]),
        ("/_cat/indices/{index}", &["get"][..]),
        ("/_index_template", &["get"][..]),
        ("/_data_stream", &["get"][..]),
        ("/_data_stream/{name}", &["delete", "get", "put"][..]),
        ("/_data_stream/_stats", &["get"][..]),
        ("/_data_stream/{name}/_stats", &["get"][..]),
        (
            "/_index_template/{name}",
            &["delete", "get", "head", "post", "put"][..],
        ),
        ("/{alias}/_rollover", &["post"][..]),
        ("/{alias}/_rollover/{new_index}", &["post"][..]),
        ("/_aliases", &["get", "post"][..]),
        ("/_mapping", &["get"][..]),
        ("/_resolve/index/{name}", &["get"][..]),
        ("/_cat/templates", &["get"][..]),
        ("/_cat/templates/{name}", &["get"][..]),
        ("/_cat/plugins", &["get"][..]),
        (
            "/{index}/_alias/{name}",
            &["delete", "get", "head", "post", "put"][..],
        ),
        ("/_alias", &["get"][..]),
        ("/_alias/{name}", &["get", "head"][..]),
        ("/{index}/_alias", &["get"][..]),
        ("/_plugins/_rollup/jobs", &["get"][..]),
        ("/_plugins/_rollup/jobs/{id}", &["delete", "get", "put"][..]),
        ("/_plugins/_rollup/jobs/{id}/_start", &["post"][..]),
        ("/_plugins/_rollup/jobs/{id}/_stop", &["post"][..]),
        ("/_plugins/_rollup/jobs/{id}/_explain", &["get"][..]),
        ("/_plugins/_sm/policies", &["get"][..]),
        (
            "/_plugins/_sm/policies/{name}",
            &["delete", "get", "post", "put"][..],
        ),
        ("/_plugins/_sm/policies/{name}/_start", &["post"][..]),
        ("/_plugins/_sm/policies/{name}/_stop", &["post"][..]),
        ("/_plugins/_sm/policies/{names}/_explain", &["get"][..]),
        ("/_plugins/_ism/policies", &["get"][..]),
        (
            "/_plugins/_ism/policies/{id}",
            &["delete", "get", "put"][..],
        ),
        ("/_plugins/_ism/add/{index}", &["post"][..]),
        ("/_plugins/_ism/remove/{index}", &["post"][..]),
        ("/_plugins/_ism/explain", &["get"][..]),
        ("/_plugins/_ism/explain/{index}", &["get"][..]),
        ("/_edgewit/{index}/_changes", &["get"][..]),
        (OPENAPI_PATH, &["get"][..]),
        (DOCS_PATH, &["get"][..]),
    ] {
        assert_eq!(
            methods_of(&paths[path]),
            expected.iter().copied().collect::<BTreeSet<_>>(),
            "methods of {path}"
        );
    }
}

/// The structured error body for `error_type`, with `reason` in `error` and `root_cause[0]`.
fn structured_error(error_type: &str, reason: &str, status: u16) -> Value {
    json!({
        "error": {
            "root_cause": [{"type": error_type, "reason": reason}],
            "type": error_type,
            "reason": reason
        },
        "status": status
    })
}

/// T-30: the `/_edgewit` routes answer any method but GET with the structured 405 and `Allow: GET`.
#[rstest]
#[case::post_openapi(Method::POST, OPENAPI_PATH)]
#[case::post_docs(Method::POST, DOCS_PATH)]
#[case::post_docs_asset(Method::POST, "/_edgewit/docs/swagger-ui.css")]
#[case::delete_openapi(Method::DELETE, OPENAPI_PATH)]
#[tokio::test]
async fn edgewit_routes_answer_wrong_method_with_structured_405(
    server: AppServer,
    #[case] method: Method,
    #[case] path: &str,
) {
    let response = server.method(method.clone(), path).await;

    response.assert_status(StatusCode::METHOD_NOT_ALLOWED);
    assert!(content_type(&response).starts_with("application/json"));
    assert_eq!(response.header(ALLOW), "GET");
    let reason =
        format!("Incorrect HTTP method for uri [{path}] and method [{method}], allowed: [GET]");
    assert_eq!(
        response.json::<Value>(),
        structured_error("method_not_allowed_exception", &reason, 405)
    );
}

/// T-30: the `/_edgewit` routes refuse an unknown query parameter with the structured 400.
#[rstest]
#[case::openapi(OPENAPI_PATH)]
#[case::docs(DOCS_PATH)]
#[case::docs_asset("/_edgewit/docs/swagger-ui.css")]
#[tokio::test]
async fn edgewit_routes_reject_unknown_parameter(server: AppServer, #[case] path: &str) {
    let response = server.get(&format!("{path}?foo=1")).await;

    response.assert_status(StatusCode::BAD_REQUEST);
    assert!(content_type(&response).starts_with("application/json"));
    let reason = format!("request [{path}] contains unrecognized parameter: [foo]");
    assert_eq!(
        response.json::<Value>(),
        structured_error("illegal_argument_exception", &reason, 400)
    );
}
