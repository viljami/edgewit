//! `limits.max_body_bytes` on the released image (spec §6): over the limit is OpenSearch's `413` with no body, with
//! or without a `Content-Length`; the default allows bodies past axum's own 2 MB default.
//!
//! The boundary matches OpenSearch 3.10.1 run with `http.max_content_length=1kb`: 1024 bytes pass, 1025 get 413.

use reqwest::{Client, StatusCode};
use tokio::{io::BufReader, net::TcpStream};

use crate::{container::Container, raw_http::exchange};

/// A container with `limits.max_body_bytes = 1024`, and its loopback address once `GET /` answers.
async fn small_limit() -> (Container, String) {
    let container = Container::start(
        &[
            "-e",
            "EDGEWIT_LIMITS__MAX_BODY_BYTES=1024",
            "-p",
            "127.0.0.1::9200",
        ],
        &[],
    )
    .await;
    assert_eq!(container.wait_for_root(9200).await, 200);
    let address = format!("127.0.0.1:{}", container.host_port(9200).await);
    (container, address)
}

/// A create body of exactly `size` bytes, with an unknown key so a body that passes the limit gets a 400.
fn body_of(size: usize) -> String {
    let filler = size - r#"{"a":""}"#.len();
    format!(r#"{{"a":"{}"}}"#, "x".repeat(filler))
}

#[tokio::test]
async fn a_declared_length_over_the_limit_gets_413_without_a_body() {
    let (_container, address) = small_limit().await;
    let client = Client::new();

    for (path, size, expected) in [
        ("/x", 1024, StatusCode::BAD_REQUEST),
        ("/x", 1025, StatusCode::PAYLOAD_TOO_LARGE),
        ("/_bulk", 1025, StatusCode::PAYLOAD_TOO_LARGE),
    ] {
        let request = if path == "/_bulk" {
            client.post(format!("http://{address}{path}"))
        } else {
            client.put(format!("http://{address}{path}"))
        };
        let response = request
            .header("content-type", "application/json")
            .body(body_of(size))
            .send()
            .await
            .expect("request");

        assert_eq!(response.status(), expected, "{path} with {size} bytes");
        if expected == StatusCode::PAYLOAD_TOO_LARGE {
            assert_eq!(response.text().await.expect("body"), "", "{path}");
        }
    }
}

#[tokio::test]
async fn a_chunked_body_over_the_limit_gets_413_without_a_body() {
    let (_container, address) = small_limit().await;

    for path in ["/x", "/_bulk"] {
        let method = if path == "/_bulk" { "POST" } else { "PUT" };
        let body = body_of(1025);
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\n\
             Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
            body.len()
        );
        let mut reader = BufReader::new(TcpStream::connect(&address).await.expect("connect"));

        let response = exchange(&mut reader, &request).await;

        assert_eq!(response.status, 413, "{path}");
        assert!(response.body.is_empty(), "{path}: {:?}", response.body);
    }
}

#[tokio::test]
async fn the_default_limit_accepts_bodies_over_2_mb() {
    let container = Container::start(&["-p", "127.0.0.1::9200"], &[]).await;
    assert_eq!(container.wait_for_root(9200).await, 200);
    let base = format!("http://127.0.0.1:{}", container.host_port(9200).await);
    let client = Client::new();
    let created = client
        .put(format!("{base}/big"))
        .json(&serde_json::json!({"mappings": {"dynamic": false}}))
        .send()
        .await
        .expect("create");
    assert_eq!(created.status(), StatusCode::OK);

    let blob = "x".repeat(3 << 20);
    let response = client
        .put(format!("{base}/big/_doc/1"))
        .json(&serde_json::json!({ "blob": blob }))
        .send()
        .await
        .expect("index");

    assert_eq!(response.status(), StatusCode::CREATED);
}
