//! `_refresh`, `_flush`, `_forcemerge` and `_cache/clear` count every copy of every shard, wherever it is, and say
//! which failed, as OpenSearch does.

use http::{Method, StatusCode};
use serde_json::json;

use super::{Cluster, ten_documents};

/// `logs` with a replica of each shard, which only a request refreshes.
const ASKED: &str = r#"{"settings":{"number_of_shards":3,"number_of_replicas":1,"refresh_interval":"-1"},
    "mappings":{"properties":{"n":{"type":"long"},"tag":{"type":"keyword"}}}}"#;

/// Removes the files of the last of the two shard copies that data node `at` holds of `logs`: the shard's number. It is
/// not shard 0, whose directory holds those of the others.
async fn break_a_copy(cluster: &Cluster, at: usize) -> u32 {
    let node = &cluster.nodes[at];
    let rows = cluster
        .get(at, "/_cat/shards/logs?format=json&h=shard,node")
        .await;
    let rows = rows.as_array().expect("shards");
    let held = rows
        .iter()
        .filter(|row| row["node"] == node.name.as_str())
        .map(|row| row["shard"].as_str().expect("a number"));
    let shard: u32 = held
        .map(|number| number.parse().expect("a number"))
        .max()
        .expect("two copies on every data node");
    let settings = cluster.get(at, "/logs/_settings").await;
    let uuid = settings["logs"]["settings"]["index"]["uuid"]
        .as_str()
        .expect("a uuid");
    let shards = node.data_dir.join("indices").join(uuid).join("shards");
    std::fs::remove_dir_all(shards.join(shard.to_string())).expect("the copy's files");
    shard
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_cannot_refresh_is_reported_and_stops_no_other() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(ASKED).await;
    let broken = cluster.node("n2");

    for (method, path) in [
        (Method::POST, "/logs/_refresh"),
        (Method::GET, "/_flush"),
        (Method::POST, "/logs/_forcemerge"),
        (Method::POST, "/_cache/clear"),
    ] {
        for asked in [at, broken] {
            let (status, answer) = cluster.call(asked, method.clone(), path, None).await;
            assert_eq!(status, StatusCode::OK, "{path}: {answer}");
            assert_eq!(
                answer,
                json!({"_shards": {"total": 6, "successful": 6, "failed": 0}}),
                "{path}"
            );
        }
    }

    let shard = break_a_copy(&cluster, broken).await;
    // OpenSearch gives `_refresh` the status of its failure, and `_flush` a 200.
    for (path, expected) in [
        ("/logs/_refresh", StatusCode::INTERNAL_SERVER_ERROR),
        ("/_flush", StatusCode::OK),
    ] {
        for asked in [at, broken] {
            let bulk = "/_bulk";
            let (status, written) = cluster
                .call(at, Method::POST, bulk, Some(&ten_documents()))
                .await;
            assert_eq!(status, StatusCode::OK, "{written}");
            assert_eq!(written["errors"], false, "{written}");

            let (status, answer) = cluster.call(asked, Method::POST, path, None).await;
            assert_eq!(status, expected, "{path}: {answer}");
            let shards = &answer["_shards"];
            assert_eq!(
                (&shards["total"], &shards["successful"], &shards["failed"]),
                (&json!(6), &json!(5), &json!(1)),
                "{path}: {answer}"
            );
            let failures = shards["failures"].as_array().expect("failures");
            assert_eq!(failures.len(), 1, "{path}: {answer}");
            let failure = &failures[0];
            assert_eq!(failure["shard"], shard, "{path}: {answer}");
            assert_eq!(failure["index"], "logs", "{path}: {answer}");
            assert_eq!(
                failure["status"], "INTERNAL_SERVER_ERROR",
                "{path}: {answer}"
            );
            assert_eq!(
                failure["reason"]["type"], "i_o_exception",
                "{path}: {answer}"
            );
        }
    }
}
