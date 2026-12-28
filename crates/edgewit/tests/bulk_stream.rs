//! `_bulk/stream` (ADR 0403): each batch is answered while the client still sends. OpenSearch streams only with a transport
//! that its distribution does not switch on, so nothing here can be compared in CI; the ADR says what was recorded.

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    body::{Body, BodyDataStream, Bytes, to_bytes},
    http::{Method, Request, StatusCode},
};
use edgewit::{detectors::job, forward::run::Source, limits::limit_body, node::Node};
use edgewit_core::{catalog::Catalog, engine::Engine};
use futures_util::{StreamExt, stream};
use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{sync::mpsc, time::timeout};
use tower::ServiceExt as _;

/// The longest body of a request that is no stream, and the longest operation of a stream.
const LONGEST: u64 = 1000;

/// How long an answer may take, and how long to wait for one that must not come.
const SOON: Duration = Duration::from_secs(20);
const A_WHILE: Duration = Duration::from_millis(300);

/// Chunks that may wait: nothing reads them until an answer is asked for.
const CHUNKS: usize = 8;

struct App {
    api: Router,
    _data: TempDir,
}

/// A stream that is open.
struct Open {
    status: StatusCode,
    sender: Option<mpsc::Sender<Bytes>>,
    answers: BodyDataStream,
}

#[fixture]
fn app() -> App {
    let data = tempfile::tempdir().expect("a directory");
    let catalog = Catalog::open(data.path()).expect("a catalog");
    let engine = Arc::new(Engine::new(Arc::new(catalog), data.path(), 15 << 20));
    engine.recover().expect("an empty node");
    let node = Arc::new(Node {
        data_dir: data.path().to_owned(),
        max_content_length: LONGEST,
        ..Node::default()
    });
    let api = edgewit::app_with(Arc::clone(&engine), Arc::clone(&node));
    let source = Source {
        engine,
        node,
        cluster: None,
    };
    job::start(source, api.clone());
    App {
        api: limit_body(api, LONGEST),
        _data: data,
    }
}

impl App {
    async fn open(&self, method: Method, path: &str) -> Open {
        let (sender, receiver) = mpsc::channel::<Bytes>(CHUNKS);
        let chunks = stream::unfold(receiver, |mut receiver| async move {
            let chunk = receiver.recv().await?;
            Some((Ok::<_, std::io::Error>(chunk), receiver))
        });
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/x-ndjson")
            .body(Body::from_stream(chunks))
            .expect("a request");
        let Ok(response) = self.api.clone().oneshot(request).await;
        Open {
            status: response.status(),
            sender: Some(sender),
            answers: response.into_body().into_data_stream(),
        }
    }

    async fn count(&self, index: &str) -> Value {
        let path = format!("/{index}/_count");
        let request = Request::get(path).body(Body::empty()).expect("a request");
        let Ok(response) = self.api.clone().oneshot(request).await;
        let body = to_bytes(response.into_body(), usize::MAX).await;
        let body: Value = serde_json::from_slice(&body.expect("a body")).expect("JSON");
        body["count"].clone()
    }
}

impl Open {
    async fn send(&self, lines: &str) {
        let sender = self.sender.as_ref().expect("an open stream");
        let sent = sender.send(Bytes::copy_from_slice(lines.as_bytes()));
        sent.await.expect("somebody who reads");
    }

    fn end(&mut self) {
        self.sender = None;
    }

    /// The next answer as it is sent; `None` once there are no more.
    async fn text(&mut self) -> Option<String> {
        let next = timeout(SOON, self.answers.next()).await.expect("an answer");
        next.map(|chunk| String::from_utf8_lossy(&chunk.expect("a chunk")).into_owned())
    }

    async fn answer(&mut self) -> Option<Value> {
        let text = self.text().await?;
        Some(serde_json::from_str(&text).expect("JSON"))
    }

    /// The ids of the documents that the next answer is about.
    async fn ids(&mut self) -> Vec<String> {
        let answer = self.answer().await.unwrap_or_default();
        let items = answer["items"].as_array().cloned().unwrap_or_default();
        let ids = items.iter().map(|item| item["index"]["_id"].as_str());
        ids.map(|id| id.unwrap_or("none").to_owned()).collect()
    }
}

fn document(id: u32) -> String {
    format!("{{\"index\":{{\"_index\":\"a\",\"_id\":\"{id}\"}}}}\n{{\"n\":{id}}}\n")
}

#[rstest]
#[tokio::test]
async fn a_chunk_is_answered_while_the_stream_is_open(app: App) {
    let mut open = app.open(Method::POST, "/_bulk/stream?refresh=true").await;
    assert_eq!(open.status, StatusCode::OK);

    open.send(&document(1)).await;
    let first = open.text().await.unwrap_or_default();
    let found = app.count("a").await;
    open.send(&[document(2), document(3)].concat()).await;
    let second = open.ids().await;
    open.end();

    assert!(first.ends_with("}\r\n"), "{first}");
    let first: Value = serde_json::from_str(&first).expect("JSON");
    assert_eq!(first["items"][0]["index"]["status"], json!(201));
    assert_eq!(found, json!(1));
    assert_eq!(second, ["2", "3"]);
    assert_eq!(open.answer().await, None);
}

#[rstest]
#[tokio::test]
async fn an_operation_may_come_in_pieces(app: App) {
    let mut open = app
        .open(Method::PUT, "/b/_bulk/stream?filter_path=items.*.result")
        .await;

    open.send("{\"index\":").await;
    open.send("{}}\n").await;
    open.send("{\"n\":1}\n").await;

    assert_eq!(
        open.answer().await,
        Some(json!({"items": [{"index": {"result": "created"}}]}))
    );
}

#[rstest]
#[tokio::test]
async fn a_batch_waits_for_its_size(app: App) {
    let mut open = app.open(Method::POST, "/_bulk/stream?batch_size=2").await;

    open.send(&document(1)).await;
    let early = timeout(A_WHILE, open.answers.next()).await;
    open.send(&document(2)).await;
    let full = open.ids().await;
    open.send(&document(3)).await;
    open.end();

    assert!(early.is_err(), "{early:?}");
    assert_eq!(full, ["1", "2"]);
    assert_eq!(open.ids().await, ["3"]);
    assert_eq!(open.answer().await, None);
}

#[rstest]
#[tokio::test]
async fn a_batch_waits_for_its_interval(app: App) {
    let mut open = app
        .open(Method::POST, "/_bulk/stream?batch_interval=400ms")
        .await;

    open.send(&document(1)).await;
    open.send(&document(2)).await;
    let first = open.ids().await;
    open.send(&document(3)).await;
    let second = open.ids().await;

    assert_eq!(first, ["1", "2"]);
    assert_eq!(second, ["3"]);
}

#[rstest]
#[case::unknown_action(
    "{\"nope\":{}}\n",
    "Malformed action/metadata line [1], expected one of [create, delete, index, update] but found [nope]"
)]
#[case::no_index(
    "{\"delete\":{\"_id\":\"1\"}}\n",
    "Validation Failed: 1: index is missing;"
)]
#[tokio::test]
async fn a_refused_batch_is_the_last_answer(app: App, #[case] lines: &str, #[case] reason: &str) {
    let mut open = app.open(Method::POST, "/_bulk/stream").await;

    open.send(&document(1)).await;
    let written = open.ids().await;
    open.send(lines).await;
    let refused = open.answer().await.unwrap_or_default();

    assert_eq!(written, ["1"]);
    assert_eq!(refused["error"]["reason"], json!(reason));
    assert_eq!(refused["status"], json!(400));
    assert_eq!(open.answer().await, None);
}

#[rstest]
#[case::a_line(
    "{\"index\":{\"_index\":\"a\"}}\n{\"n\":1}",
    "The bulk request must be terminated by a newline [\\n]"
)]
#[case::a_document(
    "{\"index\":{\"_index\":\"a\"}}\n",
    "Validation Failed: 1: no requests added;"
)]
#[tokio::test]
async fn what_the_client_left_unfinished_is_refused(
    app: App,
    #[case] lines: &str,
    #[case] reason: &str,
) {
    let mut open = app.open(Method::POST, "/_bulk/stream").await;

    open.send(lines).await;
    open.end();
    let refused = open.answer().await.unwrap_or_default();

    assert_eq!(refused["error"]["reason"], json!(reason));
    assert_eq!(open.answer().await, None);
}

#[rstest]
#[tokio::test]
async fn a_failed_document_does_not_end_the_stream(app: App) {
    let mut open = app.open(Method::POST, "/_bulk/stream").await;

    open.send(&document(1)).await;
    open.answer().await;
    open.send("{\"index\":{\"_index\":\"a\"}}\n{\"n\":\"x\"}\n")
        .await;
    let failed = open.answer().await.unwrap_or_default();
    open.send(&document(2)).await;

    assert_eq!(failed["errors"], json!(true));
    assert_eq!(open.ids().await, ["2"]);
}

#[rstest]
#[tokio::test]
async fn only_an_operation_has_a_longest_size(app: App) {
    let mut open = app.open(Method::POST, "/_bulk/stream").await;

    for id in 0..50 {
        open.send(&document(id)).await;
        assert_eq!(open.ids().await, [id.to_string()]);
    }
    open.send("{\"index\":{\"_index\":\"a\"}}\n").await;
    open.send(&format!("{{\"t\":\"{}", "x".repeat(1000))).await;
    let refused = open.answer().await.unwrap_or_default();

    assert_eq!(
        refused["error"]["type"],
        json!("content_too_long_exception")
    );
    assert_eq!(open.answer().await, None);
}

#[rstest]
#[case::size("batch_size=0")]
#[case::unknown("x=1")]
#[case::of_bulk("refresh=x")]
#[tokio::test]
async fn a_wrong_parameter_is_refused_before_anything_is_read(app: App, #[case] query: &str) {
    let open = app
        .open(Method::POST, &format!("/_bulk/stream?{query}"))
        .await;

    assert_eq!(open.status, StatusCode::BAD_REQUEST);
}
