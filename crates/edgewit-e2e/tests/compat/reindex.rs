//! `POST /_reindex` within one cluster and without a script, as OpenSearch 3.10.1 answers it.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/reindex/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    delete_by_query::{counters, ids, index_with_documents},
    index::{delete_index_quietly, put_index, unique_name},
};

fn copied(total: u64, created: u64, updated: u64, version_conflicts: u64) -> Value {
    json!({
        "timed_out": false, "total": total, "created": created, "updated": updated, "deleted": 0, "batches": 1,
        "version_conflicts": version_conflicts, "noops": 0, "retries": {"bulk": 0, "search": 0},
        "throttled_millis": 0, "requests_per_second": -1.0, "throttled_until_millis": 0, "failures": [],
    })
}

/// An empty index with the mappings of [`index_with_documents`].
async fn empty_index(prefix: &str) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_replicas": 0},
        "mappings": {"properties": {"x": {"type": "long"}, "s": {"type": "keyword"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    name
}

fn body(source: &Value, dest: &Value) -> String {
    json!({"source": source, "dest": dest}).to_string()
}

#[tokio::test]
async fn reindex_copies_documents_and_then_updates_them() {
    let source = index_with_documents("reindex-src").await;
    let dest = empty_index("reindex-dst").await;
    let all = body(&json!({"index": source}), &json!({"index": dest}));

    let first = ok("POST", "/_reindex?refresh=true", Some(&all)).await;
    let copied_ids = ids(&dest).await;
    let doc = ok("GET", &format!("/{dest}/_doc/4"), None).await;
    let again = ok("POST", "/_reindex?refresh=true", Some(&all)).await;
    let create = json!({
        "conflicts": "proceed",
        "source": {"index": source},
        "dest": {"index": dest, "op_type": "create"},
    });
    let conflicting = ok("POST", "/_reindex", Some(&create.to_string())).await;

    delete_index_quietly(&source).await;
    delete_index_quietly(&dest).await;
    assert_eq!(counters(&first), copied(5, 5, 0, 0));
    assert_eq!(copied_ids, ["1", "2", "3", "4", "5"]);
    assert_eq!(doc["_source"], json!({"x": 4, "s": "b"}));
    assert_eq!(counters(&again), copied(5, 0, 5, 0));
    assert_eq!(counters(&conflicting), copied(5, 0, 0, 5));
}

#[tokio::test]
async fn reindex_copies_what_the_query_matches_up_to_max_docs() {
    let source = index_with_documents("reindex-query").await;
    let dest = empty_index("reindex-query-dst").await;
    let only_b = json!({
        "source": {"index": source, "query": {"term": {"s": "b"}}},
        "dest": {"index": dest},
    });
    let limited = json!({
        "max_docs": 1,
        "source": {"index": source, "query": {"term": {"s": "a"}}},
        "dest": {"index": dest},
    });

    let by_query = ok("POST", "/_reindex?refresh=true", Some(&only_b.to_string())).await;
    let after_query = ids(&dest).await;
    let one = ok("POST", "/_reindex?refresh=true", Some(&limited.to_string())).await;
    let after_one = ids(&dest).await;

    delete_index_quietly(&source).await;
    delete_index_quietly(&dest).await;
    assert_eq!(counters(&by_query), copied(2, 2, 0, 0));
    assert_eq!(after_query, ["4", "5"]);
    assert_eq!(counters(&one), copied(1, 1, 0, 0));
    assert_eq!(after_one.len(), 3, "{after_one:?}");
}

#[tokio::test]
async fn reindex_runs_the_dest_pipeline_and_counts_a_dropped_copy_as_updated() {
    let source = index_with_documents("reindex-pipe").await;
    let marked = empty_index("reindex-pipe-marked").await;
    let dropped = empty_index("reindex-pipe-dropped").await;
    let mark = unique_name("mark");
    let drop = unique_name("drop");
    let set = json!({"processors": [{"set": {"field": "s", "value": "z"}}]}).to_string();
    let none = json!({"processors": [{"drop": {}}]}).to_string();
    ok("PUT", &format!("/_ingest/pipeline/{mark}"), Some(&set)).await;
    ok("PUT", &format!("/_ingest/pipeline/{drop}"), Some(&none)).await;
    let into = |dest: &str, pipeline: &str| {
        body(
            &json!({"index": source}),
            &json!({"index": dest, "pipeline": pipeline}),
        )
    };

    let set_answer = ok(
        "POST",
        "/_reindex?refresh=true",
        Some(&into(&marked, &mark)),
    )
    .await;
    let doc = ok("GET", &format!("/{marked}/_doc/4"), None).await;
    let drop_answer = ok(
        "POST",
        "/_reindex?refresh=true",
        Some(&into(&dropped, &drop)),
    )
    .await;
    let left = ok("GET", &format!("/{dropped}/_count"), None).await;

    for pipeline in [&mark, &drop] {
        ok("DELETE", &format!("/_ingest/pipeline/{pipeline}"), None).await;
    }
    for index in [&source, &marked, &dropped] {
        delete_index_quietly(index).await;
    }
    assert_eq!(counters(&set_answer), copied(5, 5, 0, 0));
    assert_eq!(doc["_source"], json!({"x": 4, "s": "z"}));
    assert_eq!(counters(&drop_answer), copied(5, 0, 5, 0));
    assert_eq!(left["count"], 0, "{left}");
}

#[tokio::test]
async fn reindex_creates_a_missing_destination() {
    let source = index_with_documents("reindex-new").await;
    let dest = unique_name("reindex-new-dst");

    let answer = ok(
        "POST",
        "/_reindex?refresh=true",
        Some(&body(&json!({"index": source}), &json!({"index": dest}))),
    )
    .await;
    let count = ok("GET", &format!("/{dest}/_count"), None).await;

    delete_index_quietly(&source).await;
    delete_index_quietly(&dest).await;
    assert_eq!(counters(&answer), copied(5, 5, 0, 0));
    assert_eq!(count["count"], 5, "{count}");
}

#[tokio::test]
async fn reindex_refuses_what_opensearch_refuses() {
    let source = index_with_documents("reindex-refused").await;
    let missing = unique_name("reindex-missing");
    let into_itself = body(&json!({"index": source}), &json!({"index": source}));
    let from_missing = body(
        &json!({"index": missing}),
        &json!({"index": format!("{missing}-dst")}),
    );

    let cases = [
        (
            refused("POST", "/_reindex", Some(&into_itself)).await,
            (
                400,
                "action_request_validation_exception",
                format!(
                    "Validation Failed: 1: reindex cannot write into an index its reading from [{source}];"
                ),
            ),
        ),
        (
            refused("POST", "/_reindex", Some(&from_missing)).await,
            (
                404,
                "index_not_found_exception",
                format!("no such index [{missing}]"),
            ),
        ),
    ];

    delete_index_quietly(&source).await;
    delete_index_quietly(&format!("{missing}-dst")).await;
    for (got, (code, kind, reason)) in cases {
        assert_eq!(got, (code, kind.to_owned(), reason));
    }
}

const ELSEWHERE: &str = "http://other.example:9200";

/// Neither server allows a remote here: what is wrong with a request is reported first, then that its host is not on
/// the list, before anything is resolved.
#[rstest]
#[case::not_allowed("", json!({"host": ELSEWHERE}), 400, "illegal_argument_exception",
    "[other.example:9200] not allowlisted in reindex.remote.allowlist")]
#[case::not_allowed_over_https("", json!({"host": "https://other.example:443/search", "username": "u", "password": "changeme",
        "headers": {"x-a": "b"}, "socket_timeout": "1m", "connect_timeout": "10s"}), 400, "illegal_argument_exception",
    "[other.example:443] not allowlisted in reindex.remote.allowlist")]
#[case::two_slices("?slices=2", json!({"host": ELSEWHERE}), 400, "action_request_validation_exception",
    "Validation Failed: 1: reindex from remote sources doesn't support slices > 1 but was [2];")]
#[case::auto_slices("?slices=auto", json!({"host": ELSEWHERE}), 400, "action_request_validation_exception",
    "Validation Failed: 1: reindex from remote sources doesn't support slices > 1 but was [0];")]
#[tokio::test]
async fn a_remote_is_refused(
    #[case] parameters: &str,
    #[case] remote: Value,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let name = unique_name("reindex-remote");
    let request = body(
        &json!({"remote": remote, "index": name}),
        &json!({"index": name}),
    );
    let got = refused("POST", &format!("/_reindex{parameters}"), Some(&request)).await;
    assert_eq!(got, (status, kind.to_owned(), reason.to_owned()));
}

/// What is wrong within `source.remote` is the cause of an error of `source`. OpenSearch also says where in the body it
/// is, as `[line:column]`, which Edgewit leaves out.
#[rstest]
#[case::no_scheme(json!({"host": "other.example:9200"}), "illegal_argument_exception",
    "[host] must be of the form [scheme]://[host]:[port](/[pathPrefix])? but was [other.example:9200]")]
#[case::no_port(json!({"host": "http://other.example"}), "illegal_argument_exception",
    "[host] must be of the form [scheme]://[host]:[port](/[pathPrefix])? but was [http://other.example]")]
#[case::unknown_field(json!({"host": ELSEWHERE, "bogus": 1}), "illegal_argument_exception",
    "Unsupported fields in [remote]: [bogus]")]
#[case::timeout(json!({"host": ELSEWHERE, "socket_timeout": "1x"}), "illegal_argument_exception",
    "failed to parse setting [socket_timeout] with value [1x] as a time value: unit is missing or unrecognized")]
#[tokio::test]
async fn a_remote_that_cannot_be_read_is_refused(
    #[case] remote: Value,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let request = body(
        &json!({"remote": remote, "index": "a"}),
        &json!({"index": "b"}),
    );
    let (status, answer) = call("POST", "/_reindex", Some(&request)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let error = &answer["error"];
    assert_eq!(error["type"], "x_content_parse_exception", "{answer}");
    let shown = error["reason"].as_str().expect("a reason");
    let shown = match shown.split_once(' ') {
        Some((place, rest)) if place != "[reindex]" => rest,
        _ => shown,
    };
    assert_eq!(
        shown, "[reindex] failed to parse field [source]",
        "{answer}"
    );
    assert_eq!(error["caused_by"]["type"], kind, "{answer}");
    assert_eq!(error["caused_by"]["reason"], reason, "{answer}");
}
