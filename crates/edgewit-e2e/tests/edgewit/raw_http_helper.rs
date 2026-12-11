//! Self-tests of the shared raw HTTP/1.1 helper (`tests/common/raw_http.rs`) against in-test peers that answer
//! with fixed bytes, so its framing and its time bound are proven without the server under test.

use std::time::{Duration, Instant};

use rstest::rstest;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

use crate::raw_http::{RawResponse, exchange, send_raw_to};

/// A peer on 127.0.0.1 that reads one request, writes `answer`, then closes the connection or, with `keep_open`,
/// holds it until the test ends. Returns its address.
async fn peer(answer: &'static [u8], keep_open: bool) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0_u8; 1024];
        let _ = socket.read(&mut request).await;
        socket.write_all(answer).await.unwrap();
        if keep_open {
            tokio::time::sleep(Duration::from_mins(1)).await;
        }
    });
    address
}

fn assert_hello(response: &RawResponse) {
    assert_eq!(response.status, 200);
    assert_eq!(
        response.body,
        b"hello",
        "{:?}",
        String::from_utf8_lossy(&response.body)
    );
}

#[rstest]
#[case::content_length(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-Case: Length\r\n\r\nhello")]
#[case::chunked(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nX-Case: Chunked\r\n\r\n3;x=1\r\nhel\r\n2\r\nlo\r\n0\r\n\r\n")]
#[case::close_delimited(b"HTTP/1.1 200 OK\r\nX-Case: Close\r\n\r\nhello")]
#[tokio::test]
async fn reads_each_body_framing(#[case] answer: &'static [u8]) {
    let address = peer(answer, false).await;

    let response = send_raw_to(&address, "GET / HTTP/1.1").await;

    assert_hello(&response);
    assert!(
        response.header("x-case").is_some(),
        "header names are lowercased"
    );
}

#[tokio::test]
async fn reads_two_responses_on_one_connection() {
    let address = peer(
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhelloHTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello",
        true,
    )
    .await;
    let mut reader = BufReader::new(TcpStream::connect(&address).await.unwrap());

    let first = exchange(&mut reader, "GET /1 HTTP/1.1\r\n\r\n").await;
    let second = exchange(&mut reader, "GET /2 HTTP/1.1\r\n\r\n").await;

    assert_hello(&first);
    assert_hello(&second);
}

/// A peer that promises 10 body bytes, sends 3 and keeps the connection open must not hang the test.
#[tokio::test]
async fn short_body_times_out_naming_the_request() {
    let address = peer(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc", true).await;
    let started = Instant::now();

    let outcome =
        tokio::spawn(async move { send_raw_to(&address, "GET /slow HTTP/1.1").await }).await;

    assert!(
        started.elapsed() < Duration::from_secs(12),
        "took {:?}",
        started.elapsed()
    );
    let panic = outcome.err().expect("the helper panics").into_panic();
    let message = panic.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(message.contains("timed out"), "{message}");
    assert!(message.contains("GET /slow HTTP/1.1"), "{message}");
}
