//! Data streams in a cluster (ADR 0130): any node takes the write that creates one, and every node reads it.

use std::path::Path;

use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, SETTLE};

const TEMPLATE: &str = r#"{"index_patterns":["logs-*"],"data_stream":{},"template":{
    "settings":{"number_of_shards":3,"number_of_replicas":1}}}"#;
const DOCUMENT: &str = r#"{"@timestamp":1}"#;

const ADOPT: HeaderName = HeaderName::from_static("x-edgewit-adopt");

async fn ok(cluster: &Cluster, at: usize, method: Method, path: &str, body: Option<&str>) -> Value {
    let (status, answer) = cluster.call(at, method.clone(), path, body).await;
    assert!(status.is_success(), "{method} {path}: {status} {answer}");
    answer
}

fn repository(dir: &Path) -> Vec<(String, String)> {
    let path = dir.join("repo").to_string_lossy().into_owned();
    vec![("EDGEWIT_PATH__REPO".to_owned(), path)]
}

/// The names and generations of the streams node `at` knows.
async fn streams(cluster: &Cluster, at: usize) -> Vec<(String, u64)> {
    let answer = cluster.get(at, "/_data_stream").await;
    let streams = answer["data_streams"].as_array().expect("streams");
    streams
        .iter()
        .map(|stream| {
            let name = stream["name"].as_str().expect("a name").to_owned();
            (name, stream["generation"].as_u64().expect("a generation"))
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_write_on_any_node_creates_the_stream() {
    let cluster = Cluster::start_with(repository).await;
    ok(
        &cluster,
        0,
        Method::PUT,
        "/_index_template/logs",
        Some(TEMPLATE),
    )
    .await;

    for at in 0..cluster.nodes.len() {
        let stream = format!("logs-{at}");
        let backing = format!(".ds-{stream}-000001");
        // The first two arrive before the stream exists, at once.
        let auto = format!("/{stream}/_doc");
        let named = format!("/{stream}/_create/1");
        let (first, second) = tokio::join!(
            ok(&cluster, at, Method::POST, &auto, Some(DOCUMENT)),
            ok(&cluster, at, Method::PUT, &named, Some(DOCUMENT)),
        );
        assert_eq!(
            (&first["_index"], &second["_index"]),
            (&json!(backing), &json!(backing))
        );

        let action = json!({"create": {"_index": stream}});
        let lines = format!("{action}\n{DOCUMENT}\n").repeat(9)
            + &format!(
                "{}\n{DOCUMENT}\n",
                json!({"index": {"_index": stream, "_id": "2"}})
            );
        let answer = ok(&cluster, at, Method::POST, "/_bulk", Some(&lines)).await;
        let items = answer["items"].as_array().expect("items");
        assert!(
            items[..9]
                .iter()
                .all(|item| item["create"]["_index"] == backing.as_str()),
            "{answer}"
        );
        assert_eq!(items[9]["index"]["status"], 400, "{answer}");

        let (status, answer) = cluster
            .call(
                at,
                Method::PUT,
                &format!("/{stream}/_doc/1"),
                Some(DOCUMENT),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        assert_eq!(
            answer["error"]["reason"],
            "only write ops with an op_type of create are allowed in data streams"
        );
        ok(
            &cluster,
            at,
            Method::POST,
            &format!("/{stream}/_refresh"),
            None,
        )
        .await;
        for reader in 0..cluster.nodes.len() {
            for name in [&stream, &backing] {
                let count = cluster.get(reader, &format!("/{name}/_count")).await;
                assert_eq!(count["count"], 11, "{name} on {reader}: {count}");
            }
        }
        let shown = cluster
            .get(at, &format!("/_data_stream/{stream}/_stats"))
            .await;
        assert_eq!(shown["data_streams"][0]["maximum_timestamp"], 1, "{shown}");
    }

    restored(&cluster).await;

    for at in 0..cluster.nodes.len() {
        ok(
            &cluster,
            at,
            Method::DELETE,
            &format!("/_data_stream/logs-{at}"),
            None,
        )
        .await;
        let (status, _) = cluster
            .call(at, Method::GET, &format!("/.ds-logs-{at}-000001"), None)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}

/// A restore through a node that is not the manager makes a stream again, which every node knows.
async fn restored(cluster: &Cluster) {
    let manager = cluster.manager(0).await;
    let at = (0..cluster.nodes.len())
        .find(|at| cluster.nodes[*at].name != manager)
        .expect("a node that is not the manager");
    let location = r#"{"type":"fs","settings":{"location":"b"}}"#;
    ok(cluster, at, Method::PUT, "/_snapshot/b", Some(location)).await;
    let taken = "/_snapshot/b/s?wait_for_completion=true";
    ok(
        cluster,
        at,
        Method::PUT,
        taken,
        Some(r#"{"indices":"logs-0"}"#),
    )
    .await;
    let rename = r#"{"rename_pattern":"logs-0","rename_replacement":"logs-copy"}"#;
    let restore = "/_snapshot/b/s/_restore?wait_for_completion=true";
    ok(cluster, at, Method::POST, restore, Some(rename)).await;

    let copy = ("logs-copy".to_owned(), 1);
    for reader in 0..cluster.nodes.len() {
        assert!(
            streams(cluster, reader).await.contains(&copy),
            "node {reader}"
        );
    }
    let count = cluster.get(at, "/logs-copy/_count").await;
    assert_eq!(count["count"], 11, "{count}");
    ok(cluster, at, Method::DELETE, "/_data_stream/logs-copy", None).await;
}

/// The header with which nodes restore a stream does nothing in a client's request.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_cannot_make_a_stream_of_an_index() {
    let cluster = Cluster::start().await;
    ok(
        &cluster,
        0,
        Method::PUT,
        "/_index_template/logs",
        Some(TEMPLATE),
    )
    .await;
    ok(&cluster, 0, Method::PUT, "/.ds-mine-000001", None).await;
    let adopted = r#"{"backing":{"stream":"mine","timestamp_field":"@timestamp"},"indices":[".ds-mine-000001"]}"#;

    for at in 0..cluster.nodes.len() {
        let reply = cluster
            .client
            .send(
                &cluster.nodes[at].http.to_string(),
                Method::PUT,
                "/_data_stream/mine",
                &HeaderMap::from_iter([(ADOPT, HeaderValue::from_static("true"))]),
                adopted.into(),
                SETTLE,
            )
            .await
            .expect("an answer");
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    }
    assert!(streams(&cluster, 0).await.is_empty());
}
