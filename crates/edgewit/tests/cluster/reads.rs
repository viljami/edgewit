//! Reads that used to be refused in a cluster (ADR 0091): `_validate/query` validates on the shards' nodes, and
//! `_explain` reaches the node holding the document. The coordinating node `c1` holds no shards of `logs`.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, LOGS};

#[tokio::test(flavor = "multi_thread")]
async fn validate_and_explain_reach_the_shards() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;

    let (status, valid) = cluster
        .call(
            at,
            Method::POST,
            "/logs/_validate/query?explain=true",
            Some(r#"{"query":{"term":{"tag":"t1"}}}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{valid}");
    assert_eq!(valid["valid"], true, "{valid}");
    let explained = &valid["explanations"][0];
    assert_eq!(
        (&explained["index"], &explained["valid"]),
        (&json!("logs"), &json!(true))
    );
    let text = explained["explanation"].as_str().unwrap_or_default();
    assert!(text.contains("tag:t1"), "{valid}");

    let (status, every) = cluster
        .call(
            at,
            Method::POST,
            "/logs/_validate/query?all_shards=true&explain=true",
            Some(r#"{"query":{"term":{"tag":"t1"}}}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{every}");
    assert_eq!(every["_shards"]["total"], 3, "{every}");
    let shards: Vec<&Value> = every["explanations"]
        .as_array()
        .expect("explanations")
        .iter()
        .map(|entry| &entry["shard"])
        .collect();
    assert_eq!(shards, [&json!(0), &json!(1), &json!(2)]);

    let (status, invalid) = cluster
        .call(
            at,
            Method::POST,
            "/logs/_validate/query",
            Some(r#"{"query":{"term":{"n":"not-a-number"}}}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{invalid}");
    assert_eq!(invalid["valid"], false, "{invalid}");

    for id in ["0", "4", "8"] {
        let (status, explained) = cluster
            .call(
                at,
                Method::POST,
                &format!("/logs/_explain/{id}"),
                Some(&json!({"query": {"term": {"n": id.parse::<u64>().unwrap()}}}).to_string()),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{explained}");
        assert_eq!(
            (&explained["_id"], &explained["matched"]),
            (&json!(id), &json!(true)),
            "{explained}"
        );
    }
}
