//! `POST /_reindex` within one cluster and without a script, as OpenSearch 3.10.1 answers it.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/reindex/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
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
