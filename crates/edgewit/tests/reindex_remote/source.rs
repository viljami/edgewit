//! A stand-in for the cluster a reindex reads from: `GET /` and one scroll over `total` documents, for the user
//! `edge` only, and the ways a remote can fail.

use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    response::Response,
};
use http::StatusCode;
use serde_json::{Value, json};

/// Obviously fake, and unlike anything else in a log.
pub const PASSWORD: &str = "changeme-remote-7351";

/// `edge:changeme-remote-7351`, as HTTP sends it.
const LOGIN: &str = "Basic ZWRnZTpjaGFuZ2VtZS1yZW1vdGUtNzM1MQ==";

/// What the remote does instead of answering well as OpenSearch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Fault {
    #[default]
    None,
    /// Sends every request elsewhere.
    Redirect,
    /// Answers the first two searches with 429.
    Busy,
    /// Answers the first two searches with 503.
    Down,
    /// Answers every search with 400.
    Refusing,
    /// Loses the second batch: its first answer to the scroll is 504, and it goes on after it.
    Skipping,
    /// Never answers a search.
    Silent,
    /// A web page.
    Page,
    /// Elasticsearch 6.
    Old,
    /// Elasticsearch 7, the oldest that is read. It names no distribution.
    Elasticsearch7,
    /// One shard could not be searched.
    LostShard,
    /// One shard has no copy that could be searched, which only the counts say.
    MissingShard,
    /// The search gave up before its end.
    TimedOut,
    /// The index keeps no `_source`.
    NoSource,
}

#[derive(Debug, Default)]
struct Data {
    fault: Fault,
    total: usize,
    /// How many documents the scroll has given out.
    read: usize,
    /// Each request's method and path, without its parameters.
    asked: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Source {
    data: Arc<Mutex<Data>>,
}

impl Source {
    pub fn new(total: usize, fault: Fault) -> Self {
        let data = Data {
            fault,
            total,
            ..Data::default()
        };
        Self {
            data: Arc::new(Mutex::new(data)),
        }
    }

    pub fn app(&self) -> Router {
        Router::new()
            .fallback(answer)
            .with_state(Arc::clone(&self.data))
    }

    /// Serves plain HTTP and returns the address.
    pub async fn serve(&self) -> SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("an address");
        let app = self.app();
        tokio::spawn(async move { axum::serve(listener, app).await });
        address
    }

    pub fn asked(&self) -> Vec<String> {
        self.data.lock().expect("the data").asked.clone()
    }
}

fn respond(status: StatusCode, kind: &str, body: String) -> Response {
    Response::builder()
        .status(status)
        .header("content-type", kind)
        .body(Body::from(body))
        .expect("a response")
}

async fn answer(State(data): State<Arc<Mutex<Data>>>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    let query = request.uri().query().unwrap_or_default().to_owned();
    let login = request
        .headers()
        .get("authorization")
        .is_some_and(|login| login == LOGIN);
    let silent = {
        let mut data = data.lock().expect("the data");
        data.asked.push(format!("{} {path}", request.method()));
        data.fault == Fault::Silent && path != "/"
    };
    if silent {
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
    if !login {
        return respond(
            StatusCode::UNAUTHORIZED,
            "text/plain",
            "Unauthorized".into(),
        );
    }
    let mut data = data.lock().expect("the data");
    let json = |body: Value| respond(StatusCode::OK, "application/json", body.to_string());
    match (path.as_str(), data.fault) {
        (_, Fault::Redirect) => {
            let mut response = respond(StatusCode::FOUND, "text/plain", String::new());
            let elsewhere = "http://127.0.0.1:1/".parse().expect("a location");
            response.headers_mut().insert("location", elsewhere);
            response
        }
        (_, Fault::Page) => respond(StatusCode::OK, "text/html", "<html></html>".into()),
        ("/", Fault::Old) => json(json!({"version": {"number": "6.8.23"}})),
        ("/", Fault::Elasticsearch7) => json(json!({"version": {"number": "7.0.0"}})),
        ("/", _) => json(json!({"version": {"number": "3.10.1", "distribution": "opensearch"}})),
        (_, Fault::Down) if data.asked.len() < 4 => respond(
            StatusCode::SERVICE_UNAVAILABLE,
            "application/json",
            r#"{"error":"down","status":503}"#.into(),
        ),
        ("/_search/scroll", Fault::Skipping) if data.asked.len() == 3 => {
            data.page(&query);
            respond(StatusCode::GATEWAY_TIMEOUT, "text/plain", "too late".into())
        }
        (_, Fault::Refusing) => respond(
            StatusCode::BAD_REQUEST,
            "application/json",
            r#"{"error":"no","status":400}"#.into(),
        ),
        (_, Fault::Busy) if data.asked.len() < 4 => respond(
            StatusCode::TOO_MANY_REQUESTS,
            "application/json",
            r#"{"error":"busy","status":429}"#.into(),
        ),
        _ if request.method() == "DELETE" => json(json!({"succeeded": true})),
        _ => json(data.page(&query)),
    }
}

impl Data {
    /// The next batch of the scroll; the search says how many documents a batch has, and here each has two.
    fn page(&mut self, query: &str) -> Value {
        if query.contains("size=") {
            assert!(query.contains("size=2"), "{query}");
        }
        let end = (self.read + 2).min(self.total);
        let hits: Vec<Value> = (self.read..end)
            .map(|n| {
                let mut hit = json!({"_index": "logs", "_id": n.to_string(), "_score": null});
                if self.fault != Fault::NoSource {
                    hit["_source"] = json!({"n": n});
                }
                hit
            })
            .collect();
        self.read = end;
        let lost = self.fault == Fault::LostShard;
        let missing = self.fault == Fault::MissingShard;
        let failures = json!([{"shard": 0, "index": "logs", "node": "n",
            "reason": {"type": "io_exception", "reason": "the disk is gone"}}]);
        json!({
            "_scroll_id": "scroll-1",
            "took": 1,
            "timed_out": self.fault == Fault::TimedOut,
            "_shards": {"total": 2, "successful": 2 - u8::from(lost || missing), "skipped": 0, "failed": u8::from(lost),
                "failures": if lost { failures } else { json!([]) }},
            "hits": {"total": {"value": self.total, "relation": "eq"}, "hits": hits},
        })
    }
}
