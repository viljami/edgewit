//! The transport's own limits (ADR 0022): a request body larger than the transport takes is refused before it is
//! read, so one request to port 9300 cannot exhaust a node's memory.

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

use super::Cluster;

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
