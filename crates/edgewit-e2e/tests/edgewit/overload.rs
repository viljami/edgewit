//! A node that gets more work than its memory holds refuses some of it and stays up (ADR 0103, ADR 0120): document
//! writes past `indexing_pressure.memory.limit` get a 429, and so does a search past its memory limit.

use std::{fmt::Write as _, sync::Arc, time::Duration};

use edgewit_e2e::{edgewit_image, opensearch_version};
use reqwest::{Client, Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};
use tokio::task::JoinSet;

use crate::container::Container;

/// How long a real OpenSearch may take to start.
const OPENSEARCH_STARTUP: Duration = Duration::from_mins(3);

/// One container and how to reach it.
struct Server {
    container: Container,
    client: Client,
    base: String,
}

impl Server {
    async fn start(image: &str, args: &[&str]) -> Self {
        let args = [
            &[
                "-e",
                "DISABLE_SECURITY_PLUGIN=true",
                "-p",
                "127.0.0.1::9200",
            ],
            args,
        ]
        .concat();
        let container = Container::of(image, &args, &[]).await;
        container
            .wait_for_root_within(9200, OPENSEARCH_STARTUP)
            .await;
        let base = format!("http://127.0.0.1:{}", container.host_port(9200).await);
        let client = Client::builder()
            .timeout(Duration::from_mins(5))
            .build()
            .expect("a client");
        Self {
            container,
            client,
            base,
        }
    }

    async fn send(&self, method: Method, path: &str, body: String) -> (StatusCode, Value) {
        let request = self
            .client
            .request(method.clone(), format!("{}{path}", self.base))
            .header("content-type", "application/json")
            .body(body);
        let answer = async {
            let response = request.send().await?;
            let status = response.status();
            Ok::<_, reqwest::Error>((status, response.text().await?))
        };
        match answer.await {
            Ok((status, text)) => (status, serde_json::from_str(&text).unwrap_or(Value::Null)),
            Err(err) => panic!(
                "{method} {path}: {err:?}; logs:\n{}",
                self.container.logs().await
            ),
        }
    }

    async fn ok(&self, method: Method, path: &str, body: Value) -> Value {
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let (status, answer) = self.send(method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {answer}");
        answer
    }
}

/// `answer` without the size of the refused write: OpenSearch counts its own objects around the source, Edgewit the
/// body.
fn without_size(answer: &Value) -> String {
    const SIZE: &str = "coordinating_operation_bytes=";
    let text = answer.to_string();
    let mut parts = text.split(SIZE);
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        out.push_str(SIZE);
        out.push_str(part.trim_start_matches(|digit: char| digit.is_ascii_digit()));
    }
    out
}

/// The same requests to both servers, each with a limit of 2 KB, get the same answers.
#[tokio::test]
async fn a_write_past_the_limit_is_refused_as_opensearch_refuses_it() {
    let limit = ["-e", "indexing_pressure.memory.limit=2kb"];
    let edgewit = Server::start(&edgewit_image(), &limit).await;
    let image = format!("opensearchproject/opensearch:{}", opensearch_version());
    let java = [
        &limit[..],
        &[
            "-e",
            "discovery.type=single-node",
            "-e",
            "DISABLE_INSTALL_DEMO_CONFIG=true",
            "-e",
            "OPENSEARCH_JAVA_OPTS=-Xms512m -Xmx512m",
        ],
    ]
    .concat();
    let opensearch = Server::start(&image, &java).await;
    for server in [&edgewit, &opensearch] {
        server.ok(Method::PUT, "/small", json!({})).await;
        let small = json!({"text": "x"});
        server.ok(Method::PUT, "/small/_doc/1", small).await;
    }

    let document = json!({"text": "x".repeat(3000)}).to_string();
    let bulk = format!("{{\"index\":{{\"_index\":\"small\",\"_id\":\"1\"}}}}\n{document}\n");
    let update = format!("{{\"doc\":{document}}}");
    for (method, path, body) in [
        (Method::PUT, "/small/_doc/1", &document),
        (Method::POST, "/small/_doc", &document),
        (Method::PUT, "/small/_create/1", &document),
        (Method::POST, "/small/_update/1", &update),
        (Method::PUT, "/missing/_doc/1", &document),
        (Method::POST, "/_bulk", &bulk),
        (Method::POST, "/small/_bulk", &bulk),
    ] {
        let (status, ours) = edgewit.send(method.clone(), path, body.clone()).await;
        let (expected, theirs) = opensearch.send(method, path, body.clone()).await;
        assert_eq!(expected, StatusCode::TOO_MANY_REQUESTS, "{path}: {theirs}");
        assert_eq!(status, expected, "{path}: {ours}");
        assert_eq!(without_size(&ours), without_size(&theirs), "{path}");
    }

    let stats = |answer: &Value| {
        let node = answer["nodes"]
            .as_object()
            .and_then(|nodes| nodes.values().next());
        node.expect("a node")["indexing_pressure"]["memory"].clone()
    };
    let path = "/_nodes/stats/indexing_pressure";
    let ours = stats(&edgewit.ok(Method::GET, path, Value::Null).await);
    let theirs = stats(&opensearch.ok(Method::GET, path, Value::Null).await);
    assert_eq!(ours["limit_in_bytes"], 2048, "{ours}");
    assert_eq!(theirs["limit_in_bytes"], 2048, "{theirs}");
    assert_eq!(ours["total"]["coordinating_rejections"], 7, "{ours}");
    assert_eq!(ours["current"]["all_in_bytes"], 0, "{ours}");
    // The plugins of OpenSearch's image write too, and some of their writes pass the limit.
    let refused = theirs["total"]["coordinating_rejections"].as_u64();
    assert!(refused >= Some(7), "{theirs}");
}

/// A bulk of about 5 MB: 500 documents of writer `writer`.
fn five_megabytes(writer: usize) -> String {
    let padding = "x".repeat(10_400);
    let mut lines = String::new();
    for n in 0..500 {
        let _ = write!(
            lines,
            "{{\"index\":{{\"_id\":\"{writer}-{n}\"}}}}\n{{\"n\":{n},\"p\":\"{n}{padding}\"}}\n"
        );
    }
    lines
}

#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn parallel_bulks_get_an_answer_and_the_node_keeps_what_it_acknowledged(
    #[values("512m", "1g")] memory: &str,
) {
    const WRITERS: usize = 200;
    let server = Arc::new(Server::start(&edgewit_image(), &["--memory", memory]).await);
    server.ok(Method::PUT, "/load", json!({})).await;

    let mut writes = JoinSet::new();
    for writer in 0..WRITERS {
        let server = Arc::clone(&server);
        let body = five_megabytes(writer);
        writes.spawn(async move { server.send(Method::POST, "/load/_bulk", body).await });
    }
    let answers = writes.join_all().await;

    let mut acknowledged = 0;
    for (status, answer) in &answers {
        if *status == StatusCode::TOO_MANY_REQUESTS {
            assert_eq!(answer["error"]["type"], "rejected_execution_exception");
            continue;
        }
        assert_eq!(*status, StatusCode::OK, "{answer}");
        assert_eq!(answer["errors"], false, "a bulk is written whole");
        acknowledged += 500;
    }
    assert!(acknowledged > 0, "every bulk was refused");
    server.ok(Method::POST, "/load/_refresh", Value::Null).await;
    let count = server.ok(Method::GET, "/load/_count", Value::Null).await;
    assert_eq!(count["count"], acknowledged);
}

/// Searches that each took a node down before searches counted their memory (ADR 0103).
#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn searches_with_too_many_buckets_leave_the_node_up(#[values("512m", "1g")] memory: &str) {
    let server = Server::start(&edgewit_image(), &["--memory", memory]).await;
    let mapping =
        json!({"mappings": {"properties": {"k": {"type": "keyword"}, "n": {"type": "long"}}}});
    server.ok(Method::PUT, "/load", mapping).await;
    for part in 0..10 {
        let mut lines = String::new();
        for n in part * 10_000..(part + 1) * 10_000 {
            let _ = write!(lines, "{{\"index\":{{}}}}\n{{\"k\":\"k{n}\",\"n\":{n}}}\n");
        }
        let (status, answer) = server.send(Method::POST, "/load/_bulk", lines).await;
        assert_eq!((status, &answer["errors"]), (StatusCode::OK, &json!(false)));
    }
    server.ok(Method::POST, "/load/_refresh", Value::Null).await;

    let every_key =
        |sub: Value| json!({"a": {"terms": {"field": "k", "size": 100_000}, "aggs": sub}});
    let hits = json!({"h": {"top_hits": {"size": 10}}});
    for aggs in [
        every_key(json!({"b": {"terms": {"field": "n", "size": 100}}})),
        every_key(hits.clone()),
        every_key(json!({"b": {"terms": {"field": "n", "size": 100}, "aggs": hits}})),
        every_key(json!({"c": {"cardinality": {"field": "n", "precision_threshold": 40_000}}})),
        every_key(json!({"p": {"percentiles": {"field": "n"}}})),
        json!({"h": {"histogram": {"field": "n", "interval": 0.0001, "min_doc_count": 0}}}),
    ] {
        let body = json!({"size": 0, "aggs": aggs}).to_string();
        let (status, answer) = server.send(Method::POST, "/load/_search", body).await;
        assert_ne!(status, StatusCode::OK, "{aggs} returned every bucket");
        assert!(
            answer["error"]["type"].is_string(),
            "{aggs}: {status} {answer}"
        );
    }

    let count = server.ok(Method::GET, "/load/_count", Value::Null).await;
    assert_eq!(count["count"], 100_000);
}
