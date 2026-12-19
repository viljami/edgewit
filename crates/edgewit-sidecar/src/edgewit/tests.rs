use std::{sync::Arc, time::Duration};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::Mutex,
};

use super::*;
use crate::config::{Batch, Credentials};

/// A fake Edgewit that answers each request with the next scripted `(status, body)` and keeps every request.
struct Fake {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    async fn start(answers: Vec<(u16, Value)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let answers = Arc::new(Mutex::new(answers.into_iter()));
        let seen = requests.clone();
        tokio::spawn(async move {
            loop {
                let (socket, _) = listener.accept().await.unwrap();
                let (seen, answers) = (seen.clone(), answers.clone());
                tokio::spawn(async move {
                    let (read, mut write) = socket.into_split();
                    let mut read = BufReader::new(read);
                    loop {
                        let mut head = String::new();
                        let mut length = 0;
                        loop {
                            let mut line = String::new();
                            if read.read_line(&mut line).await.unwrap_or(0) == 0 {
                                return;
                            }
                            if let Some(value) =
                                line.to_ascii_lowercase().strip_prefix("content-length:")
                            {
                                length = value.trim().parse().unwrap();
                            }
                            if line == "\r\n" {
                                break;
                            }
                            head.push_str(&line);
                        }
                        let mut body = vec![0; length];
                        read.read_exact(&mut body).await.unwrap();
                        seen.lock()
                            .await
                            .push(format!("{head}\n{}", String::from_utf8(body).unwrap()));
                        let (status, answer) =
                            answers.lock().await.next().expect("a scripted answer");
                        let answer = answer.to_string();
                        let response = format!(
                            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{answer}",
                            answer.len()
                        );
                        write.write_all(response.as_bytes()).await.unwrap();
                    }
                });
            }
        });
        Self { url, requests }
    }

    /// The `_id`s each request carried, in order.
    async fn ids(&self) -> Vec<Vec<String>> {
        self.requests
            .lock()
            .await
            .iter()
            .map(|request| {
                let (_, body) = request.split_once("\n\n").unwrap();
                body.lines()
                    .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                    .filter_map(|line| line["create"]["_id"].as_str().map(str::to_owned))
                    .collect()
            })
            .collect()
    }
}

fn edgewit(url: &str, credentials: Option<(&str, &str)>) -> Edgewit {
    Edgewit::new(Sink {
        url: url.to_owned(),
        index: "logs".to_owned(),
        credentials: credentials.map(|(username, password)| Credentials {
            username: username.to_owned(),
            password: password.to_owned(),
        }),
        batch: Batch {
            docs: 10,
            bytes: 1 << 20,
            wait: Duration::from_millis(1),
        },
    })
}

fn docs(count: usize) -> Vec<Doc> {
    (0..count)
        .map(|at| Doc::new(format!("s:{at}"), br#"{"n": 1}"#).unwrap())
        .collect()
}

fn items(statuses: &[u16]) -> (u16, Value) {
    let items: Vec<Value> = statuses
        .iter()
        .map(|status| json!({"create": {"status": status, "error": {"type": "t", "reason": "r"}}}))
        .collect();
    (200, json!({"errors": true, "items": items}))
}

fn refused(status: u16) -> (u16, Value) {
    (
        status,
        json!({"error": {"type": "parse_exception", "reason": "bad"}, "status": status}),
    )
}

#[tokio::test]
async fn only_the_items_to_retry_are_sent_again() {
    let fake = Fake::start(vec![items(&[201, 503, 409]), items(&[201])]).await;
    let (_stop, shutdown) = Shutdown::manual();
    let settled = edgewit(&fake.url, None).settle(&docs(3), &shutdown).await;
    assert_eq!(settled, vec![Settled::Delivered; 3]);
    assert_eq!(fake.ids().await, [vec!["s:0", "s:1", "s:2"], vec!["s:1"]]);
}

#[tokio::test]
async fn a_refused_request_is_split_until_its_culprit_is_rejected_alone() {
    let fake = Fake::start(vec![
        refused(400),
        items(&[201]),
        refused(413),
        items(&[201]),
        refused(413),
    ])
    .await;
    let (_stop, shutdown) = Shutdown::manual();
    let settled = edgewit(&fake.url, None).settle(&docs(3), &shutdown).await;
    assert_eq!(
        settled,
        vec![
            Settled::Delivered,
            Settled::Delivered,
            Settled::Rejected("HTTP 413: bad".to_owned()),
        ]
    );
    assert_eq!(
        fake.ids().await,
        [
            vec!["s:0", "s:1", "s:2"],
            vec!["s:0"],
            vec!["s:1", "s:2"],
            vec!["s:1"],
            vec!["s:2"]
        ]
    );
}

#[tokio::test]
async fn rejected_items_are_not_sent_again() {
    let fake = Fake::start(vec![items(&[400, 201])]).await;
    let (_stop, shutdown) = Shutdown::manual();
    let settled = edgewit(&fake.url, None).settle(&docs(2), &shutdown).await;
    assert_eq!(
        settled,
        vec![Settled::Rejected("400 t: r".to_owned()), Settled::Delivered]
    );
    assert_eq!(fake.ids().await.len(), 1);
}

#[tokio::test]
async fn a_failed_request_is_sent_again_whole() {
    let fake = Fake::start(vec![refused(503), refused(401), items(&[201, 201])]).await;
    let (_stop, shutdown) = Shutdown::manual();
    let settled = edgewit(&fake.url, None).settle(&docs(2), &shutdown).await;
    assert_eq!(settled, vec![Settled::Delivered; 2]);
    assert_eq!(fake.ids().await, vec![vec!["s:0", "s:1"]; 3]);
}

#[tokio::test]
async fn the_credentials_are_sent_as_basic() {
    let fake = Fake::start(vec![items(&[201])]).await;
    let (_stop, shutdown) = Shutdown::manual();
    edgewit(&fake.url, Some(("sidecar", "changeme")))
        .settle(&docs(1), &shutdown)
        .await;
    let request = fake.requests.lock().await[0].to_ascii_lowercase();
    assert!(request.starts_with("post /_bulk http/1.1\r\n"), "{request}");
    assert!(
        request.contains("authorization: basic c2lkzwnhcjpjagfuz2vtzq==\r\n"),
        "{request}"
    );
    assert!(
        request.contains("content-type: application/x-ndjson\r\n"),
        "{request}"
    );
}

#[tokio::test]
async fn a_stop_leaves_what_edgewit_did_not_answer_pending() {
    // Nothing listens on the port, so every attempt fails and is retried until the stop.
    let port = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let (stop, shutdown) = Shutdown::manual();
    let edgewit = edgewit(&format!("http://127.0.0.1:{port}"), None);
    let settling = tokio::spawn(async move { edgewit.settle(&docs(2), &shutdown).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    stop.send(true).unwrap();
    let settled = tokio::time::timeout(Duration::from_secs(5), settling)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled, vec![Settled::Pending; 2]);
}
