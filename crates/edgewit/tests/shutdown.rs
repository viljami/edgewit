//! `edgewit::serve` drains and returns when its shutdown future resolves (T-74, spec §2 C8).
//!
//! Each test drives `serve` over raw TCP, so it controls exactly when a connection is idle, in flight or closed.

use std::{net::SocketAddr, time::Duration};

use axum::{Router, routing::get};
use rstest::{fixture, rstest};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::{Instant, sleep, timeout},
};

/// The drain limit the task fixes in `serve.rs`.
const DRAIN_LIMIT: Duration = Duration::from_secs(5);

/// How long the slow handler of AC2 takes.
const SLOW: Duration = Duration::from_secs(1);

/// The task's delay between sending a request and resolving the trigger.
const TRIGGER_DELAY: Duration = Duration::from_millis(200);

/// `serve` running on a loopback port, with the trigger that shuts it down.
struct Running {
    addr: SocketAddr,
    trigger: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl Running {
    async fn start(app: Router) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (trigger, fired) = oneshot::channel::<()>();
        let task = tokio::spawn(edgewit::serve(listener, app, async {
            fired.await.ok();
        }));
        Self {
            addr,
            trigger,
            task,
        }
    }

    async fn connect(&self) -> TcpStream {
        TcpStream::connect(self.addr).await.unwrap()
    }

    /// Resolves the trigger and returns when it fired.
    fn shut_down(self) -> (Instant, SocketAddr, JoinHandle<()>) {
        self.trigger.send(()).unwrap();
        (Instant::now(), self.addr, self.task)
    }
}

/// A router whose handlers report on `entered` when a request reaches them, so a test resolves the trigger only
/// once the request is really in flight.
fn timed_router(entered: mpsc::UnboundedSender<&'static str>) -> Router {
    let slow_entered = entered.clone();
    Router::new()
        .route(
            "/slow",
            get(move || async move {
                slow_entered.send("/slow").ok();
                sleep(SLOW).await;
                "done"
            }),
        )
        .route(
            "/hang",
            get(move || async move {
                entered.send("/hang").ok();
                sleep(Duration::from_secs(60)).await;
                "never"
            }),
        )
}

#[fixture]
async fn running_app() -> Running {
    Running::start(edgewit::app()).await
}

/// `serve` with [`timed_router`], and the channel its handlers report on.
#[fixture]
async fn running_timed() -> (Running, mpsc::UnboundedReceiver<&'static str>) {
    let (entered, entries) = mpsc::unbounded_channel();
    (Running::start(timed_router(entered)).await, entries)
}

/// Sends `GET path` with `Connection: close`, so the response ends at EOF.
async fn send_closing_get(stream: &mut TcpStream, path: &str) {
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
}

/// Reads one HTTP/1.1 response framed by `Content-Length`, leaving the connection open. Returns the status line and
/// the body.
async fn read_framed_response(stream: &mut TcpStream) -> (String, String) {
    let mut received = Vec::new();
    let mut chunk = [0_u8; 4096];
    let header_end = loop {
        if let Some(at) = received.windows(4).position(|window| window == b"\r\n\r\n") {
            break at + 4;
        }
        let read = stream.read(&mut chunk).await.unwrap();
        assert_ne!(read, 0, "EOF before the end of the headers: {received:?}");
        received.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8(received[..header_end].to_vec()).unwrap();
    let length: usize = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse().unwrap())
        })
        .unwrap_or_else(|| panic!("no Content-Length in {head:?}"));
    while received.len() < header_end + length {
        let read = stream.read(&mut chunk).await.unwrap();
        assert_ne!(read, 0, "EOF before the end of the body");
        received.extend_from_slice(&chunk[..read]);
    }
    let status_line = head.lines().next().unwrap_or_default().to_owned();
    let body = String::from_utf8(received[header_end..header_end + length].to_vec()).unwrap();
    (status_line, body)
}

#[rstest]
#[tokio::test]
async fn t74_ac1_idle_server_stops_and_releases_the_port(#[future] running_app: Running) {
    let (_, addr, task) = running_app.await.shut_down();

    timeout(Duration::from_secs(1), task)
        .await
        .expect("serve did not complete within 1 s of the trigger")
        .unwrap();
    let refused = TcpStream::connect(addr).await;
    assert!(
        refused.is_err(),
        "a connect after shutdown succeeded: {refused:?}"
    );
}

#[rstest]
#[tokio::test]
async fn t74_ac2_request_in_flight_finishes_before_serve_returns(
    #[future] running_timed: (Running, mpsc::UnboundedReceiver<&'static str>),
) {
    let (running, mut entries) = running_timed.await;
    let mut stream = running.connect().await;
    send_closing_get(&mut stream, "/slow").await;
    assert_eq!(entries.recv().await, Some("/slow"));
    sleep(TRIGGER_DELAY).await;
    let (triggered, _, task) = running.shut_down();

    // The handler still has about 800 ms to go: `serve` must be waiting for it, not gone.
    sleep(Duration::from_millis(300)).await;
    assert!(
        !task.is_finished(),
        "serve returned while /slow was still in flight"
    );
    let mut response = String::new();
    timeout(Duration::from_secs(2), stream.read_to_string(&mut response))
        .await
        .expect("no complete response within 2 s of the trigger")
        .unwrap();
    assert!(
        response.starts_with("HTTP/1.1 200 OK\r\n"),
        "response: {response:?}"
    );
    assert!(response.ends_with("\r\n\r\ndone"), "response: {response:?}");
    timeout(
        Duration::from_secs(2).saturating_sub(triggered.elapsed()),
        task,
    )
    .await
    .expect("serve did not complete within 2 s of the trigger")
    .unwrap();
}

#[rstest]
#[tokio::test]
async fn t74_ac3_hung_request_is_cut_off_at_the_drain_limit(
    #[future] running_timed: (Running, mpsc::UnboundedReceiver<&'static str>),
) {
    let (running, mut entries) = running_timed.await;
    let mut stream = running.connect().await;
    send_closing_get(&mut stream, "/hang").await;
    assert_eq!(entries.recv().await, Some("/hang"));
    sleep(TRIGGER_DELAY).await;
    let (triggered, _, task) = running.shut_down();

    timeout(Duration::from_secs(10), task)
        .await
        .expect("serve did not complete within 10 s of the trigger")
        .unwrap();
    let drained = triggered.elapsed();
    assert!(
        drained >= DRAIN_LIMIT,
        "serve returned after {drained:?}, before the {DRAIN_LIMIT:?} drain limit"
    );
    assert!(
        drained <= Duration::from_millis(6500),
        "serve returned after {drained:?}, more than 6.5 s after the trigger"
    );
}

#[rstest]
#[tokio::test]
async fn t74_ac4_idle_keep_alive_connection_is_closed(#[future] running_app: Running) {
    let running = running_app.await;
    let mut stream = running.connect().await;
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    let (status_line, _) = read_framed_response(&mut stream).await;
    assert_eq!(status_line, "HTTP/1.1 200 OK");

    let (triggered, _, task) = running.shut_down();

    let mut rest = Vec::new();
    let read = timeout(Duration::from_secs(1), stream.read_to_end(&mut rest))
        .await
        .expect("the idle connection was not closed within 1 s of the trigger");
    assert!(
        read.is_ok_and(|_| rest.is_empty()),
        "expected a clean EOF, got {rest:?}"
    );
    timeout(
        Duration::from_secs(1).saturating_sub(triggered.elapsed()),
        task,
    )
    .await
    .expect("serve did not complete within 1 s of the trigger")
    .unwrap();
}
