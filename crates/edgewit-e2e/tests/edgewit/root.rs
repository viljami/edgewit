//! `GET /` as Edgewit reports it, and HTTP/1.1 keep-alive on the listener.

use std::time::Duration;

use edgewit_e2e::base_url;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;

#[tokio::test]
async fn t001_ac2_get_root_identifies_edgewit() {
    let body: Value = reqwest::get(format!("{}/", base_url()))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(body["name"], "edgewit");
    assert_eq!(body["cluster_name"], "edgewit");
    for pointer in [
        "/cluster_uuid",
        "/version/build_type",
        "/version/build_hash",
        "/version/build_date",
        "/version/lucene_version",
    ] {
        let value = body.pointer(pointer).and_then(Value::as_str);
        assert!(
            value.is_some_and(|s| !s.is_empty()),
            "{pointer} must be a non-empty string in {body}"
        );
    }
    let build_date = body["version"]["build_date"].as_str().unwrap();
    assert!(
        chrono::DateTime::parse_from_rfc3339(build_date).is_ok(),
        "build_date {build_date} is not an ISO 8601 date-time"
    );
}

/// Host and port of `EDGEWIT_URL`, e.g. `localhost:9200`.
fn authority() -> String {
    let url = base_url();
    let rest = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
    rest.split('/').next().unwrap().to_owned()
}

/// Reads one HTTP/1.1 response and returns its status line. Handles `Content-Length` and chunked bodies.
async fn read_response(reader: &mut BufReader<TcpStream>) -> String {
    let mut status_line = String::new();
    reader.read_line(&mut status_line).await.unwrap();
    let mut content_length = None;
    let mut chunked = false;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            content_length = Some(value.parse::<usize>().unwrap());
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            chunked = value.eq_ignore_ascii_case("chunked");
        }
    }
    if chunked {
        loop {
            let mut size_line = String::new();
            reader.read_line(&mut size_line).await.unwrap();
            let size_hex = size_line.trim_end().split(';').next().unwrap();
            let size = usize::from_str_radix(size_hex, 16).unwrap();
            let mut chunk = vec![0; size + 2];
            reader.read_exact(&mut chunk).await.unwrap();
            if size == 0 {
                break;
            }
        }
    } else {
        let mut body =
            vec![0; content_length.expect("response has neither Content-Length nor chunked body")];
        reader.read_exact(&mut body).await.unwrap();
    }
    status_line
}

#[tokio::test]
async fn t001_ac4_http1_keep_alive_serves_two_requests_on_one_connection() {
    let authority = authority();
    let request = format!("GET / HTTP/1.1\r\nHost: {authority}\r\n\r\n");
    let stream = TcpStream::connect(&authority).await.unwrap();
    let mut reader = BufReader::new(stream);

    for attempt in ["first", "second"] {
        reader
            .get_mut()
            .write_all(request.as_bytes())
            .await
            .unwrap();
        let status_line = timeout(Duration::from_secs(10), read_response(&mut reader))
            .await
            .unwrap_or_else(|_| panic!("{attempt} response timed out"));
        assert!(
            status_line.starts_with("HTTP/1.1 200"),
            "{attempt} response status line: {status_line:?}"
        );
    }
}
