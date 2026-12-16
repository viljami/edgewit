//! `GET /_cluster/health` as Edgewit reports it, and h2c multiplexing on one connection.

use std::time::Duration;

use edgewit_e2e::base_url;
use insta::assert_json_snapshot;
use reqwest::StatusCode;
use serde_json::Value;
use tokio::net::TcpStream;
use tokio::time::timeout;

use edgewit_testkit_snapshot::redacting;

use crate::{container::Container, index::quiet_cluster, raw_http::authority, response::get};

/// The exact health body of a single-node Edgewit (AC8). The shard counts are one per primary (T-63), and other
/// tests' indices come and go on the shared server, so they are redacted here and pinned by
/// `cluster_health_counts_indices` in a container of its own. Those indices may ask for replicas, which one node
/// cannot assign, so the status is green or yellow; it is yellow exactly when a replica is unassigned.
fn assert_single_node(body: &Value) {
    assert_eq!(
        body["active_shards"], body["active_primary_shards"],
        "{body}"
    );
    let unassigned = body["unassigned_shards"].as_u64().unwrap();
    let expected = if unassigned == 0 { "green" } else { "yellow" };
    assert_eq!(body["status"], expected, "{body}");
    // Several cases or calls share this inline snapshot, which insta rejects unless allowed.
    insta::allow_duplicates! {
        redacting(&[
            ".active_primary_shards",
            ".active_shards",
            ".active_shards_percent_as_number",
            ".status",
            ".unassigned_shards",
        ]).bind(|| {
        assert_json_snapshot!(body, @r#"
            {
              "active_primary_shards": "[integer]",
              "active_shards": "[integer]",
              "active_shards_percent_as_number": "[float]",
              "cluster_name": "edgewit",
              "delayed_unassigned_shards": 0,
              "discovered_cluster_manager": true,
              "discovered_master": true,
              "initializing_shards": 0,
              "number_of_data_nodes": 1,
              "number_of_in_flight_fetch": 0,
              "number_of_nodes": 1,
              "number_of_pending_tasks": 0,
              "relocating_shards": 0,
              "status": "[string]",
              "task_max_waiting_in_queue_millis": 0,
              "timed_out": false,
              "unassigned_shards": "[integer]"
            }
        "#);
        });
    }
}

#[tokio::test]
async fn t001_ac8_health_reports_a_single_node() {
    let _quiet = quiet_cluster().await;
    let response = get("/_cluster/health").await;

    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["cluster_name"], "edgewit");
    assert_eq!(body["number_of_nodes"], 1);
    assert_single_node(&body);
}

/// Sends 5 × `GET /` and 5 × `GET /_cluster/health` as concurrent streams on one h2c connection before reading
/// any response. Returns `(path, status, version, body)` per stream.
async fn multiplexed_responses() -> (Vec<(&'static str, u16, http::Version, Value)>, usize) {
    let tcp = TcpStream::connect(authority()).await.unwrap();
    let (client, connection) = h2::client::handshake(tcp).await.unwrap();
    tokio::spawn(async move {
        connection.await.ok();
    });

    let mut pending = Vec::new();
    for path in ["/", "/_cluster/health"].repeat(5) {
        let request = http::Request::get(format!("{}{path}", base_url()))
            .body(())
            .unwrap();
        let mut sender = client.clone().ready().await.unwrap();
        let (response, _) = sender.send_request(request, true).unwrap();
        pending.push((path, response));
    }

    let mut responses = Vec::new();
    for (path, response) in pending {
        let response = response.await.unwrap();
        let status = response.status().as_u16();
        let version = response.version();
        let mut body = response.into_body();
        let mut bytes = Vec::new();
        while let Some(chunk) = body.data().await {
            let chunk = chunk.unwrap();
            body.flow_control().release_capacity(chunk.len()).unwrap();
            bytes.extend_from_slice(&chunk);
        }
        responses.push((
            path,
            status,
            version,
            serde_json::from_slice(&bytes).unwrap(),
        ));
    }
    (responses, client.current_max_send_streams())
}

#[tokio::test]
async fn t001_ac5_h2c_multiplexes_ten_streams_on_one_connection() {
    let root: Value = get("/").await.json().await.unwrap();

    let (responses, max_streams) = timeout(Duration::from_secs(10), multiplexed_responses())
        .await
        .expect("h2c responses timed out");

    assert_eq!(responses.len(), 10);
    for (path, status, version, body) in responses {
        assert_eq!(status, 200, "{path}");
        assert_eq!(version, http::Version::HTTP_2, "{path}");
        if path == "/" {
            assert_eq!(body, root, "{path}");
        } else {
            assert_single_node(&body);
        }
    }
    assert!(
        max_streams >= 10,
        "server allows only {max_streams} concurrent streams"
    );
}

/// Every primary is active; a replica stays unassigned, so the cluster is yellow while an index asks for one and
/// green again once none does, as on a one-node OpenSearch. In a container of its own, so the counts are known.
#[tokio::test]
async fn cluster_health_counts_indices() {
    let container = Container::start(&["-p", "127.0.0.1::9200"], &[]).await;
    assert_eq!(container.wait_for_root(9200).await, 200);
    let base = format!("http://127.0.0.1:{}", container.host_port(9200).await);
    let client = reqwest::Client::new();
    for (name, body) in [
        (
            "a",
            r#"{"settings":{"number_of_replicas":0,"number_of_shards":2}}"#,
        ),
        ("b", r#"{"settings":{"number_of_replicas":2}}"#),
        ("c", ""),
    ] {
        let response = client
            .put(format!("{base}/{name}"))
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "PUT /{name}");
    }
    let health = || async {
        let response = reqwest::get(format!("{base}/_cluster/health"))
            .await
            .unwrap();
        response.json::<Value>().await.unwrap()
    };
    let delete = |name: &'static str| {
        let request = client.delete(format!("{base}/{name}"));
        async move { request.send().await.unwrap().status() }
    };

    let all = health().await;
    let deleted_c = delete("c").await;
    let without_c = health().await;
    let deleted_b = delete("b").await;
    let only_a = health().await;

    // (status, active primaries, unassigned replicas)
    for (body, (status, active, unassigned)) in [
        (&all, ("yellow", 4, 3)),
        (&without_c, ("yellow", 3, 2)),
        (&only_a, ("green", 2, 0)),
    ] {
        assert_eq!(body["status"], status, "{body}");
        assert_eq!(body["active_primary_shards"], active, "{body}");
        assert_eq!(body["active_shards"], active, "{body}");
        assert_eq!(body["unassigned_shards"], unassigned, "{body}");
        let percent = f64::from(active) / f64::from(active + unassigned) * 100.0;
        assert_eq!(body["active_shards_percent_as_number"], percent, "{body}");
    }
    assert_eq!((deleted_c, deleted_b), (StatusCode::OK, StatusCode::OK));
}
