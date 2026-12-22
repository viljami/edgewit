//! The first write to an index creates it, whichever node takes the write (ADR 0124).

use std::collections::BTreeSet;

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

/// The nodes that are not the elected manager.
async fn others(cluster: &Cluster) -> Vec<usize> {
    let manager = cluster.manager(0).await;
    (0..cluster.nodes.len())
        .filter(|at| cluster.nodes[*at].name != manager)
        .collect()
}

async fn count(cluster: &Cluster, index: &str) -> Value {
    let refresh = format!("/{index}/_refresh");
    let (status, refreshed) = cluster.call(0, Method::POST, &refresh, None).await;
    assert_eq!(
        (status, &refreshed["_shards"]["failed"]),
        (StatusCode::OK, &json!(0)),
        "{refreshed}"
    );
    cluster.get(0, &format!("/{index}/_count")).await["count"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_write_on_any_node_creates_the_index_from_its_template() {
    let cluster = Cluster::start().await;
    let template = r#"{"index_patterns":["logs-*"],"template":{
        "settings":{"number_of_shards":3,"number_of_replicas":1},
        "mappings":{"properties":{"tag":{"type":"keyword"}}}}}"#;
    let (status, answer) = cluster
        .call(0, Method::PUT, "/_index_template/logs", Some(template))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    let doc = r#"{"tag":"a"}"#;
    let update = r#"{"doc":{"tag":"a"},"doc_as_upsert":true}"#;
    for at in others(&cluster).await {
        for (kind, method, route, body) in [
            ("put", Method::PUT, "_doc/1", doc),
            ("auto", Method::POST, "_doc", doc),
            ("create", Method::PUT, "_create/1", doc),
            ("update", Method::POST, "_update/1", update),
        ] {
            let index = format!("logs-{kind}-{at}");
            let (status, answer) = cluster
                .call(at, method, &format!("/{index}/{route}"), Some(body))
                .await;
            assert_eq!(status, StatusCode::CREATED, "{index}: {answer}");
        }
        let bulk = format!("logs-bulk-{at}");
        let lines = format!("{}\n{doc}\n", json!({"index": {"_index": bulk}})).repeat(9);
        let (_, answer) = cluster.call(at, Method::POST, "/_bulk", Some(&lines)).await;
        assert_eq!(answer["errors"], false, "{answer}");

        assert_eq!(count(&cluster, &bulk).await, 9);
        let index = cluster.get(at, &format!("/{bulk}")).await[&bulk].clone();
        assert_eq!(index["settings"]["index"]["number_of_shards"], "3");
        assert_eq!(index["mappings"]["properties"]["tag"]["type"], "keyword");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forbidden_index_is_a_404_on_every_node() {
    let cluster = Cluster::start().await;
    let setting = r#"{"persistent":{"action.auto_create_index":"-no-*,+*"}}"#;
    let (status, answer) = cluster
        .call(0, Method::PUT, "/_cluster/settings", Some(setting))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    let reason = "no such index [no-1] and [action.auto_create_index] contains [-no-*] which forbids automatic \
                  creation of the index";
    let lines = concat!(
        r#"{"index":{"_index":"no-1","_id":"1"}}"#,
        "\n{\"n\":1}\n",
        r#"{"index":{"_index":"yes","_id":"1"}}"#,
        "\n{\"n\":1}\n",
    );
    for at in 0..cluster.nodes.len() {
        let (status, answer) = cluster
            .call(at, Method::PUT, "/no-1/_doc/1", Some(r#"{"n":1}"#))
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
        assert_eq!(answer["error"]["reason"], reason);
        let (_, answer) = cluster.call(at, Method::POST, "/_bulk", Some(lines)).await;
        assert_eq!(answer["items"][0]["index"]["error"]["reason"], reason);
        assert!(answer["items"][1]["index"]["error"].is_null(), "{answer}");
    }
}

/// 50 clients on every node, all writing to 20 indices that do not exist: each index is created once, and every
/// write that was acknowledged is there.
#[tokio::test(flavor = "multi_thread")]
async fn racing_first_writes_create_each_index_once_and_lose_nothing() {
    const CLIENTS: usize = 50;
    const INDICES: usize = 20;
    let cluster = Cluster::start().await;

    let writes = (0..CLIENTS).map(|client| {
        let cluster = &cluster;
        async move {
            let at = client % cluster.nodes.len();
            let mut uuids = Vec::new();
            for n in 0..INDICES {
                // Each client starts elsewhere, so every index has several first writers.
                let index = format!("race-{}", (n + client / 5) % INDICES);
                let doc = Some(r#"{"n":1}"#);
                let (status, answer) = if client % 2 == 0 {
                    let path = format!("/{index}/_doc/{client}");
                    cluster.call(at, Method::PUT, &path, doc).await
                } else {
                    let action = json!({"index": {"_index": index, "_id": client.to_string()}});
                    let lines = format!("{action}\n{{\"n\":1}}\n");
                    let (_, answer) = cluster.call(at, Method::POST, "/_bulk", Some(&lines)).await;
                    let status = answer["items"][0]["index"]["status"].as_u64().unwrap_or(0);
                    let status = u16::try_from(status).unwrap_or_default();
                    (
                        StatusCode::from_u16(status).unwrap_or(StatusCode::IM_A_TEAPOT),
                        answer,
                    )
                };
                assert_eq!(
                    status,
                    StatusCode::CREATED,
                    "client {client}, {index}: {answer}"
                );
                let path = format!("/{index}/_settings");
                let settings = cluster.get(at, &path).await;
                let uuid = &settings[&index]["settings"]["index"]["uuid"];
                uuids.push((index, uuid.as_str().unwrap_or_default().to_owned()));
            }
            uuids
        }
    });
    let seen: BTreeSet<(String, String)> = futures_util::future::join_all(writes)
        .await
        .into_iter()
        .flatten()
        .collect();

    assert_eq!(seen.len(), INDICES, "an index was created twice: {seen:?}");
    for n in 0..INDICES {
        assert_eq!(
            count(&cluster, &format!("race-{n}")).await,
            CLIENTS,
            "race-{n}"
        );
    }
}
