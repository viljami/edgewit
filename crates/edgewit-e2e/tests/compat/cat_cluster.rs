//! The `_cat` APIs about the node and its storage: `master`, `cluster_manager`, `pending_tasks`, `thread_pool`,
//! `allocation`, `repositories`, `snapshots`, `segments` and `recovery`, as JSON.
//! <https://docs.opensearch.org/3.10/api-reference/cat/index/>
//!
//! Other tests' indices may exist on the shared server, so only this test's own indices are asserted.

use std::time::Duration;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// The sorted keys of a `_cat` JSON row.
fn keys(row: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = row
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

/// A fresh two-shard index with three refreshed documents.
async fn filled(prefix: &str) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 0},
        "mappings": {"properties": {"n": {"type": "long"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let bulk = "{\"index\":{\"_id\":\"1\"}}\n{\"n\":1}\n{\"index\":{\"_id\":\"2\"}}\n{\"n\":2}\n\
                {\"index\":{\"_id\":\"3\"}}\n{\"n\":3}\n";
    let answer = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(bulk)).await;
    assert_eq!(answer["errors"], false, "{answer}");
    name
}

#[rstest]
#[case::master("/_cat/master?format=json", &["host", "id", "ip", "node"])]
#[case::cluster_manager("/_cat/cluster_manager?format=json", &["host", "id", "ip", "node"])]
#[case::thread_pool("/_cat/thread_pool?format=json", &["active", "name", "node_name", "queue", "rejected"])]
#[tokio::test]
async fn a_node_api_answers_its_columns(#[case] path: &str, #[case] columns: &[&str]) {
    let rows = ok("GET", path, None).await;

    let rows = rows.as_array().expect("array");
    assert!(!rows.is_empty(), "{path}");
    for row in rows {
        assert_eq!(keys(row), columns, "{row}");
    }
}

#[tokio::test]
async fn cat_pending_tasks_and_repositories_answer_lists() {
    let pending = ok("GET", "/_cat/pending_tasks?format=json", None).await;
    let repositories = ok("GET", "/_cat/repositories?format=json", None).await;
    let header = ok(
        "GET",
        "/_cat/pending_tasks?v&h=insertOrder,timeInQueue,priority,source",
        None,
    )
    .await;

    assert!(pending.is_array(), "{pending}");
    assert!(repositories.is_array(), "{repositories}");
    // Another test may have a task queued on OpenSearch, so only the header line is asserted.
    let first = header.as_str().and_then(|text| text.lines().next());
    assert_eq!(
        first.map(|line| line.split_whitespace().collect::<Vec<_>>()),
        Some(vec!["insertOrder", "timeInQueue", "priority", "source"]),
        "{header}"
    );
}

#[tokio::test]
async fn cat_allocation_counts_the_shards_of_the_node() {
    let rows = ok("GET", "/_cat/allocation?format=json", None).await;

    let node = rows
        .as_array()
        .expect("array")
        .iter()
        .find(|row| row["node"] != "UNASSIGNED")
        .expect("a node row");
    assert_eq!(
        keys(node),
        [
            "disk.avail",
            "disk.indices",
            "disk.percent",
            "disk.total",
            "disk.used",
            "host",
            "ip",
            "node",
            "shards"
        ],
        "{node}"
    );
    assert!(
        node["shards"].as_str().unwrap().parse::<u64>().is_ok(),
        "{node}"
    );
}

#[tokio::test]
async fn cat_segments_lists_the_segments_of_each_shard() {
    let name = filled("cat-segments").await;
    ok(
        "POST",
        &format!("/{name}/_forcemerge?max_num_segments=1"),
        None,
    )
    .await;

    let rows = ok("GET", &format!("/_cat/segments/{name}?format=json"), None).await;

    delete_index_quietly(&name).await;
    let rows = rows.as_array().expect("array");
    let docs: u64 = rows
        .iter()
        .map(|row| row["docs.count"].as_str().unwrap().parse::<u64>().unwrap())
        .sum();
    assert_eq!(docs, 3, "{rows:?}");
    for row in rows {
        assert_eq!(
            keys(row),
            [
                "committed",
                "compound",
                "docs.count",
                "docs.deleted",
                "generation",
                "index",
                "ip",
                "prirep",
                "searchable",
                "segment",
                "shard",
                "size",
                "size.memory",
                "version"
            ],
            "{row}"
        );
        assert_eq!(row["index"], name.as_str(), "{row}");
        assert_eq!(row["prirep"], "p", "{row}");
        assert_eq!(row["searchable"], "true", "{row}");
    }
}

#[tokio::test]
async fn cat_recovery_shows_a_new_index_started_from_an_empty_store() {
    let name = filled("cat-recovery").await;

    let rows = ok(
        "GET",
        &format!(
            "/_cat/recovery/{name}?format=json&h=index,shard,type,stage,files_percent,bytes_percent"
        ),
        None,
    )
    .await;

    delete_index_quietly(&name).await;
    let mut rows = rows.as_array().expect("array").clone();
    rows.sort_by_key(|row| row["shard"].as_str().unwrap().to_owned());
    let expected: Vec<Value> = ["0", "1"]
        .iter()
        .map(|shard| {
            json!({
                "index": name, "shard": shard, "type": "empty_store", "stage": "done",
                "files_percent": "0.0%", "bytes_percent": "0.0%",
            })
        })
        .collect();
    assert_eq!(rows, expected);
}

#[rstest]
#[case::missing_repository(
    "/_cat/snapshots/cat-no-such-repository",
    404,
    "repository_missing_exception",
    "[cat-no-such-repository] missing"
)]
#[case::missing_index(
    "/_cat/segments/cat-no-such-index",
    404,
    "index_not_found_exception",
    "no such index [cat-no-such-index]"
)]
#[case::unknown_parameter(
    "/_cat/recovery?foo=1",
    400,
    "illegal_argument_exception",
    "request [/_cat/recovery] contains unrecognized parameter: [foo]"
)]
#[tokio::test]
async fn a_cat_api_refuses_what_opensearch_refuses(
    #[case] path: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let answer = refused("GET", path, None).await;

    assert_eq!(answer, (status, kind.to_owned(), reason.to_owned()));
}

/// How `path` shows its one size with each `bytes`.
#[rstest]
#[case::indices("/_cat/indices/{index}?h=store.size")]
#[case::shards("/_cat/shards/{index}?h=store")]
#[tokio::test]
async fn bytes_shows_sizes_in_one_unit(#[case] path: &str) {
    let name = unique_name("cat-bytes");
    let body = json!({"settings": {"number_of_replicas": 0}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let long = json!({"text": "word ".repeat(2000)}).to_string();
    let bulk = format!("/{name}/_bulk?refresh=true");
    let doc = format!("{{\"index\":{{}}}}\n{long}\n");
    ok("POST", &bulk, Some(&doc)).await;
    let path = path.replace("{index}", &name);

    let size = async |unit: &str| {
        let answer = ok("GET", &format!("{path}&bytes={unit}&format=json"), None).await;
        let size = answer[0].as_object().and_then(|row| row.values().next());
        let size = size.and_then(Value::as_str).map(str::parse::<u64>);
        size.expect("a size").expect("a whole number")
    };
    // OpenSearch shows the size it last computed, up to 10 seconds ago (`index.store.stats_refresh_interval`): that of
    // the index before the document, at first.
    let written = async {
        while size("b").await < 1024 {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    let waited = tokio::time::timeout(Duration::from_mins(1), written).await;
    let mut shown = Vec::new();
    for unit in ["b", "k", "kb", "gb"] {
        shown.push(size(unit).await);
    }

    delete_index_quietly(&name).await;
    assert!(waited.is_ok(), "{shown:?}");
    assert_eq!(shown[1], shown[0] / 1024, "{shown:?}");
    assert_eq!(shown[2], shown[1], "{shown:?}");
    assert_eq!(shown[3], 0, "{shown:?}");
}

/// One node holds no replica, so there is no row.
#[tokio::test]
async fn cat_segment_replication_lists_replicas_alone() {
    let name = unique_name("cat-segrep");
    let body = json!({"settings": {
        "number_of_shards": 1,
        "number_of_replicas": 1,
        "replication.type": "SEGMENT",
    }});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);

    let rows = ok("GET", &format!("/_cat/segment_replication/{name}?v"), None).await;
    let missing = refused("GET", "/_cat/segment_replication/cat-segrep-none", None).await;

    delete_index_quietly(&name).await;
    let header: Vec<&str> = rows.as_str().unwrap().split_whitespace().collect();
    assert_eq!(
        header,
        [
            "shardId",
            "target_node",
            "target_host",
            "checkpoints_behind",
            "bytes_behind",
            "current_lag",
            "last_completed_lag",
            "rejected_requests"
        ]
    );
    assert_eq!(
        (missing.0, missing.1.as_str()),
        (404, "index_not_found_exception")
    );
}

#[tokio::test]
async fn cat_nodeattrs_and_fielddata_show_their_columns() {
    let attributes = ok("GET", "/_cat/nodeattrs?v", None).await;
    let fielddata = ok("GET", "/_cat/fielddata/a,b?v", None).await;

    let header = |answer: &Value| {
        let line = answer.as_str().and_then(|text| text.lines().next());
        let columns = line.expect("a header line").split_whitespace();
        columns.map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(header(&attributes), ["node", "host", "ip", "attr", "value"]);
    assert_eq!(
        header(&fielddata),
        ["id", "host", "ip", "node", "field", "size"]
    );
}
