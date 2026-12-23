//! The transport's own limits (ADR 0022): a request body larger than the transport takes is refused before it is
//! read, so one request to port 9300 cannot exhaust a node's memory. And what it refuses: nodes of other clusters, changes
//! of the cluster state nodes may not make, and a restricted user's request without its user.

use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use rstest::rstest;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

use super::{
    Cluster, SETTLE,
    failover::{DOCUMENTS, message_to_replica},
};

/// The status line of the answer to a `POST` of `path` on `port` that declares a body of `length` bytes and sends
/// none of it.
async fn status_of_declared_body(port: u16, path: &str, length: u64) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect to the transport");
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {length}\r\n\r\n"
    );
    stream
        .write_all(head.as_bytes())
        .await
        .expect("send the head");
    let mut buffer = [0_u8; 128];
    let read = tokio::time::timeout(std::time::Duration::from_secs(10), stream.read(&mut buffer))
        .await
        .expect("an answer before the body")
        .expect("read");
    String::from_utf8_lossy(&buffer[..read])
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_body_past_the_transport_limit_is_refused_before_it_is_read() {
    let cluster = Cluster::start().await;
    let port = cluster.nodes[0].transport;
    // The API's limit is 100 MB by default; the transport's own messages may be twice that.
    for path in [
        "/_raft/append",
        "/_cluster_internal/join",
        "/_cluster_internal/replicate",
        "/_cluster_internal/recover",
    ] {
        assert_eq!(
            status_of_declared_body(port, path, 300 * 1024 * 1024).await,
            "HTTP/1.1 413 Payload Too Large",
            "{path}"
        );
    }
    // A forwarded request is an API request, with the API's limit.
    assert_eq!(
        status_of_declared_body(port, "/_cluster_internal/forward/_bulk", 150 * 1024 * 1024).await,
        "HTTP/1.1 413 Payload Too Large"
    );
}

/// The status and text the transport of node `at` answers a `POST` of `body` to `path` with.
pub async fn post(
    cluster: &Cluster,
    at: usize,
    path: &str,
    identity: Option<&'static str>,
    body: &Value,
) -> (StatusCode, String) {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    if let Some(identity) = identity {
        headers.insert("x-edgewit-identity", HeaderValue::from_static(identity));
    }
    let address = format!("127.0.0.1:{}", cluster.nodes[at].transport);
    let body = body.to_string().into();
    let reply = cluster
        .client
        .send(&address, Method::POST, path, &headers, body, SETTLE)
        .await
        .expect("an answer");
    let text = String::from_utf8_lossy(&reply.body).into_owned();
    (reply.status, text)
}

/// Two clusters that find each other by a wrong seed address must not merge.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_of_another_cluster_is_not_admitted() {
    let cluster = Cluster::start().await;
    let manager = cluster.manager(0).await;
    let request = json!({
        "cluster_name": "another-cluster",
        "member": {
            "id": "stray", "name": "stray", "raft_id": 7, "transport": "127.0.0.1:1", "http": "127.0.0.1:1",
            "roles": ["data"], "attributes": {}, "version": "1.0.0"
        }
    });

    let at = cluster.node(&manager);
    let (status, text) = post(&cluster, at, "/_cluster_internal/join", None, &request).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    assert!(
        text.starts_with("node [stray] is in cluster [another-cluster], not ["),
        "{text}"
    );
    let health = cluster.get(0, "/_cluster/health").await;
    assert_eq!(health["number_of_nodes"], cluster.nodes.len());
}

/// Nodes report their shard copies to the manager; what else changes the cluster state goes through the API.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_may_not_propose_any_other_change_of_the_cluster_state() {
    let cluster = Cluster::start().await;
    let manager = cluster.manager(0).await;
    let before = cluster.get(0, "/_cluster/health").await;
    let command = json!({"Live": []});

    let at = cluster.node(&manager);
    let (status, text) = post(&cluster, at, "/_cluster_internal/propose", None, &command).await;

    assert_eq!(
        (status, text.as_str()),
        (
            StatusCode::BAD_REQUEST,
            "not a command other nodes may propose"
        )
    );
    let after = cluster.get(0, "/_cluster/health").await;
    assert_eq!(after["number_of_nodes"], before["number_of_nodes"]);
}

/// A restricted user's request goes to a path of its own with the user in a header. Without the header it would run
/// unrestricted; on the ordinary path the header means nothing.
#[rstest]
#[case::no_user("/_cluster_internal/forward_as", None, StatusCode::BAD_REQUEST)]
#[case::unreadable_user(
    "/_cluster_internal/forward_as",
    Some("not-an-identity"),
    StatusCode::FORBIDDEN
)]
#[case::ordinary_path("/_cluster_internal/forward", Some("not-an-identity"), StatusCode::OK)]
#[tokio::test(flavor = "multi_thread")]
async fn a_restricted_users_request_does_not_run_without_the_user(
    #[case] path: &str,
    #[case] identity: Option<&'static str>,
    #[case] expected: StatusCode,
) {
    let cluster = Cluster::start().await;

    let path = format!("{path}/_search");
    let (status, text) = post(&cluster, 0, &path, identity, &json!({})).await;

    assert_eq!(status, expected, "{text}");
}

/// A primary may know a newer cluster state than its replica: the replica takes the write only once it has caught up.
#[tokio::test(flavor = "multi_thread")]
async fn a_replica_waits_for_the_cluster_state_its_primary_wrote_under() {
    let cluster = Cluster::start().await;
    let coordinator = cluster.logs(DOCUMENTS).await;
    let (replica, mut write) = message_to_replica(&cluster, coordinator).await;
    let version = async || {
        let state = cluster.get(replica, "/_cluster/state/version").await;
        state["version"].as_u64().expect("a version")
    };
    let newer = version().await + 5;
    write["state_version"] = json!(newer);
    let mut answer = std::pin::pin!(post(
        &cluster,
        replica,
        "/_cluster_internal/replicate",
        None,
        &write
    ));

    let mut seconds = 1;
    let (status, text) = loop {
        let change = json!({"index": {"refresh_interval": format!("{seconds}s")}}).to_string();
        tokio::select! {
            biased;
            answer = &mut answer => break answer,
            _ = cluster.call(coordinator, Method::PUT, "/logs/_settings", Some(&change)) => seconds += 1,
        }
    };

    assert_eq!(status, StatusCode::OK, "{text}");
    let reached = version().await;
    assert!(
        reached >= newer,
        "answered at version {reached}, before {newer}"
    );
}
