//! `if_seq_no` and `if_primary_term` in a cluster: the term is the shard's real primary term, which grows when another
//! copy takes over, so a condition read from the old primary never matches a write of the new one.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

const INDEX: &str = r#"{"settings":{"number_of_shards":1,"number_of_replicas":2,
    "unassigned":{"node_left":{"delayed_timeout":"0"}}}}"#;

/// The node holding the started primary of `logs`.
async fn primary(cluster: &Cluster, at: usize) -> Option<String> {
    let shards = cluster.get(at, "/_cat/shards/logs?format=json").await;
    let row = shards
        .as_array()?
        .iter()
        .find(|row| row["prirep"] == "p" && row["state"] == "STARTED")?;
    row["node"].as_str().map(str::to_owned)
}

async fn put(cluster: &Cluster, at: usize, seq_no: &Value, term: &Value) -> (StatusCode, Value) {
    let path = format!("/logs/_doc/1?if_seq_no={seq_no}&if_primary_term={term}");
    cluster
        .call(at, Method::PUT, &path, Some(r#"{"n":100}"#))
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_condition_from_before_a_failover_does_not_match_after_it() {
    let mut cluster = Cluster::start().await;
    let at = cluster.logs(INDEX).await;
    let before = cluster.get(at, "/logs/_doc/1").await;
    let (seq_no, old_term) = (&before["_seq_no"], &before["_primary_term"]);

    let old = primary(&cluster, at).await.expect("a primary");
    cluster.stop(cluster.node(&old)).await;
    cluster
        .wait(at, "/_cat/shards/logs?format=json", |rows| {
            rows.as_array().is_some_and(|rows| {
                rows.iter().any(|row| {
                    row["prirep"] == "p" && row["state"] == "STARTED" && row["node"] != old.as_str()
                })
            })
        })
        .await;

    let after = cluster.get(at, "/logs/_doc/1").await;
    let term = &after["_primary_term"];
    assert_eq!(&after["_seq_no"], seq_no);
    assert!(term.as_u64() > old_term.as_u64(), "{before} then {after}");

    let search = r#"{"query":{"ids":{"values":["1"]}},"seq_no_primary_term":true}"#;
    let (_, found) = cluster
        .call(at, Method::POST, "/logs/_search", Some(search))
        .await;
    let hit = &found["hits"]["hits"][0];
    assert_eq!((&hit["_seq_no"], &hit["_primary_term"]), (seq_no, term));

    let (status, refused) = put(&cluster, at, seq_no, old_term).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(
        refused["error"]["reason"],
        format!(
            "[1]: version conflict, required seqNo [{seq_no}], primary term [{old_term}]. current document has \
             seqNo [{seq_no}] and primary term [{term}]"
        )
    );

    let bulk = format!(
        "{}\n{{\"n\":101}}\n",
        json!({"index": {"_index": "logs", "_id": "1", "if_seq_no": seq_no, "if_primary_term": old_term}})
    );
    let (_, items) = cluster.call(at, Method::POST, "/_bulk", Some(&bulk)).await;
    assert_eq!(items["items"][0]["index"]["status"], 409, "{items}");

    let (status, written) = put(&cluster, at, seq_no, term).await;
    assert_eq!(status, StatusCode::OK, "{written}");
    assert_eq!(&written["_primary_term"], term);
}
