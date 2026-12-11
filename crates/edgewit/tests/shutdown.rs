//! `edgewit::serve` drains and returns when its shutdown future resolves (T-74, spec §2 C8).

use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{Router, routing::get};
use edgewit_core::{catalog::Catalog, engine::Engine};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinHandle,
    time::{Instant, sleep, timeout},
};

/// The drain limit the task fixes in `serve.rs`.
const DRAIN_LIMIT: Duration = Duration::from_secs(5);

/// Time between sending a request and resolving the trigger, so the request is in flight (AC2, AC3).
const IN_FLIGHT: Duration = Duration::from_millis(200);

/// `edgewit::serve` running on a spawned task, with the trigger that shuts it down.
struct Running {
    addr: SocketAddr,
    trigger: oneshot::Sender<()>,
    served: JoinHandle<()>,
}

impl Running {
    async fn start(app: Router) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (trigger, fired) = oneshot::channel::<()>();
        let shutdown = async move {
            fired.await.ok();
        };
        let served = tokio::spawn(edgewit::serve(listener, app, shutdown));
        Self {
            addr,
            trigger,
            served,
        }
    }

    /// Resolves the trigger and returns how long `serve` then took to complete, or `None` if it took over `limit`.
    async fn shut_down_within(self, limit: Duration) -> Option<Duration> {
        self.trigger.send(()).unwrap();
        let fired = Instant::now();
        let served = timeout(limit, self.served).await.ok()?;
        served.expect("serve panicked");
        Some(fired.elapsed())
    }
}

/// A router with `GET /slow` (1 s, then 200 `done`) and `GET /hang` (60 s).
fn slow_app() -> Router {
    Router::new()
        .route(
            "/slow",
            get(|| async {
                sleep(Duration::from_secs(1)).await;
                "done"
            }),
        )
        .route(
            "/hang",
            get(|| async {
                sleep(Duration::from_secs(60)).await;
                "hung"
            }),
        )
}

async fn send_get(addr: SocketAddr, path: &str, extra_headers: &str) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n{extra_headers}\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    stream
}

/// Reads one complete HTTP/1.1 response with a `Content-Length` body and returns its status line and body.
async fn read_response(stream: &mut TcpStream) -> (String, String) {
    let mut reader = BufReader::new(stream);
    let mut status = String::new();
    reader.read_line(&mut status).await.unwrap();
    let mut length = 0;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await.unwrap();
    (
        status.trim_end().to_owned(),
        String::from_utf8(body).unwrap(),
    )
}

fn create_server() -> Router {
    let data_dir = tempfile::tempdir().expect("create temp data_dir");
    let catalog = Catalog::open(data_dir.path()).expect("open catalog in temp data_dir");
    edgewit::app(Arc::new(Engine::new(
        Arc::new(catalog),
        data_dir.path(),
        15 << 20,
    )))
}

#[tokio::test]
async fn t74_ac1_idle_serve_returns_and_stops_listening() {
    let running = Running::start(create_server()).await;
    let addr = running.addr;

    let elapsed = running.shut_down_within(Duration::from_secs(1)).await;

    assert!(elapsed.is_some(), "serve still runs 1 s after the trigger");
    let connect = TcpStream::connect(addr).await;
    assert!(
        connect.is_err(),
        "a new connection to {addr} succeeded after serve returned"
    );
}

#[tokio::test]
async fn t74_ac2_request_in_flight_completes_before_serve_returns() {
    let running = Running::start(slow_app()).await;
    let mut stream = send_get(running.addr, "/slow", "").await;
    let client = tokio::spawn(async move { read_response(&mut stream).await });
    sleep(IN_FLIGHT).await;

    let elapsed = running.shut_down_within(Duration::from_secs(2)).await;

    let (status, body) = timeout(Duration::from_secs(1), client)
        .await
        .expect("no response to GET /slow")
        .unwrap();
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert_eq!(body, "done");
    let elapsed = elapsed.expect("serve still runs 2 s after the trigger");
    // `/slow` answers about 800 ms after the trigger; returning earlier means serve did not wait for it.
    assert!(
        elapsed >= Duration::from_millis(700),
        "serve returned {elapsed:?} after the trigger, before the response was due"
    );
}

#[tokio::test]
async fn t74_ac3_drain_stops_at_the_limit() {
    let running = Running::start(slow_app()).await;
    let _stream = send_get(running.addr, "/hang", "").await;
    sleep(IN_FLIGHT).await;

    let elapsed = running
        .shut_down_within(Duration::from_millis(6500))
        .await
        .expect("serve still runs 6.5 s after the trigger");

    assert!(
        elapsed >= DRAIN_LIMIT,
        "serve returned {elapsed:?} after the trigger, before the {DRAIN_LIMIT:?} drain limit"
    );
}

#[tokio::test]
async fn t74_ac4_idle_keep_alive_connection_is_closed() {
    let running = Running::start(create_server()).await;
    let mut stream = send_get(running.addr, "/", "").await;
    let (status, _) = read_response(&mut stream).await;
    assert_eq!(status, "HTTP/1.1 200 OK");

    let elapsed = running.shut_down_within(Duration::from_secs(1)).await;

    let mut rest = Vec::new();
    let read = timeout(Duration::from_secs(1), stream.read_to_end(&mut rest)).await;
    assert!(
        matches!(read, Ok(Ok(0))),
        "the idle connection was not closed within 1 s: {read:?}, read {rest:?}"
    );
    assert!(elapsed.is_some(), "serve still runs 1 s after the trigger");
}

/// An h2c (prior knowledge) client on `addr`: the request sender, and the task driving the connection, which ends
/// when the server closes it.
async fn h2c_connect(
    addr: SocketAddr,
) -> (h2::client::SendRequest<axum::body::Bytes>, JoinHandle<()>) {
    let tcp = TcpStream::connect(addr).await.unwrap();
    let (client, connection) = h2::client::handshake(tcp).await.unwrap();
    let driven = tokio::spawn(async move {
        connection.await.ok();
    });
    (client, driven)
}

/// Sends `GET path` on a new stream and returns the status and the whole body.
async fn h2c_get(client: &h2::client::SendRequest<axum::body::Bytes>, path: &str) -> (u16, String) {
    let request = http::Request::get(format!("http://localhost{path}"))
        .body(())
        .unwrap();
    let mut sender = client.clone().ready().await.unwrap();
    let (response, _) = sender.send_request(request, true).unwrap();
    let response = response.await.unwrap();
    let status = response.status().as_u16();
    let mut body = response.into_body();
    let mut bytes = Vec::new();
    while let Some(chunk) = body.data().await {
        let chunk = chunk.unwrap();
        body.flow_control().release_capacity(chunk.len()).unwrap();
        bytes.extend_from_slice(&chunk);
    }
    (status, String::from_utf8(bytes).unwrap())
}

/// T-79 AC1: an idle h2c connection gets GOAWAY and closes at once, so it cannot hold `serve` for the drain limit.
#[tokio::test]
async fn h2c_idle_connection_is_closed_at_once_on_shutdown() {
    let running = Running::start(create_server()).await;
    let (client, driven) = h2c_connect(running.addr).await;
    let (status, _) = h2c_get(&client, "/").await;
    assert_eq!(status, 200);

    let elapsed = running.shut_down_within(Duration::from_secs(1)).await;

    assert!(
        timeout(Duration::from_secs(1), driven).await.is_ok(),
        "the idle h2c connection was not closed within 1 s"
    );
    assert!(elapsed.is_some(), "serve still runs 1 s after the trigger");
}

/// T-79 AC2: an h2c stream in flight at the trigger still gets its full response before `serve` returns.
#[tokio::test]
async fn h2c_stream_in_flight_gets_full_response_on_shutdown() {
    let running = Running::start(slow_app()).await;
    let (client, driven) = h2c_connect(running.addr).await;
    let answered = tokio::spawn(async move { h2c_get(&client, "/slow").await });
    sleep(IN_FLIGHT).await;

    let elapsed = running.shut_down_within(Duration::from_secs(2)).await;

    let (status, body) = timeout(Duration::from_secs(1), answered)
        .await
        .expect("no response to GET /slow")
        .unwrap();
    assert_eq!((status, body.as_str()), (200, "done"));
    assert!(
        timeout(Duration::from_secs(1), driven).await.is_ok(),
        "the h2c connection was not closed after its last stream"
    );
    let elapsed = elapsed.expect("serve still runs 2 s after the trigger");
    // `/slow` answers about 800 ms after the trigger; returning earlier means serve did not wait for the stream.
    assert!(
        elapsed >= Duration::from_millis(700),
        "serve returned {elapsed:?} after the trigger, before the response was due"
    );
}
