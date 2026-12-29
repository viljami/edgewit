//! `_reindex` with `source.remote` (ADR 0136) on a node of its own process: what is copied, what a remote that fails
//! gives, HTTPS, and that the password stays out of the logs, the tasks and the answers.

mod source;

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use edgewit_cluster::client::Client;
use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use rstest::rstest;
use serde_json::{Value, json};
use source::{Fault, PASSWORD, Source};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    process::{Child, Command},
};

/// How long the node may take to start, and to answer.
const PATIENCE: Duration = Duration::from_secs(30);

/// A node that writes everything it can into its log.
struct Node {
    address: String,
    client: Client,
    log: PathBuf,
    child: Child,
    _dir: TempDir,
}

impl Node {
    /// A node that may read from this machine, with the further variables `env`. Another process may take the port
    /// before the node does; the node then ends, and the next one tries another port.
    async fn start(env: &[(&str, &Path)]) -> Self {
        for _ in 0..5 {
            if let Some(node) = Self::try_start(env).await {
                return node;
            }
        }
        panic!("every port was taken");
    }

    /// `None` when the node's port was taken.
    async fn try_start(env: &[(&str, &Path)]) -> Option<Self> {
        let dir = tempfile::tempdir().expect("a temp dir");
        let address = format!("127.0.0.1:{}", edgewit_testkit_ports::free_port());
        let log = dir.path().join("log");
        let child = Command::new(env!("CARGO_BIN_EXE_edgewit"))
            .env_clear()
            .env("EDGEWIT_DATA_DIR", dir.path().join("data"))
            .env("EDGEWIT_BIND", &address)
            .env("EDGEWIT_LOG__LEVEL", "trace")
            .env("DISABLE_SECURITY_PLUGIN", "true")
            .env("reindex.remote.allowlist", "127.0.0.1:*,localhost:*")
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&log).expect("a log file"))
            .kill_on_drop(true)
            .spawn()
            .expect("spawn edgewit");
        let mut node = Self {
            address,
            client: Client::new(None),
            log,
            child,
            _dir: dir,
        };
        let started = Instant::now();
        // Documents are refused until the node has recovered, which is after it first answers. Before the node has the
        // port, another one may answer on it.
        let listening = format!("listening on {}", node.address);
        while !(node.logged().contains(&listening)
            && matches!(node.send(Method::GET, "/_count", "").await, Ok((status, _)) if status.is_success()))
        {
            if node.child.try_wait().expect("the node's status").is_some() {
                let logged = node.logged();
                assert!(logged.contains("Address already in use"), "{logged}");
                return None;
            }
            assert!(started.elapsed() < PATIENCE, "{}", node.logged());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Some(node)
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        body: &str,
    ) -> Result<(StatusCode, Value), String> {
        let mut headers = HeaderMap::new();
        let kind = HeaderValue::from_static("application/json");
        headers.insert(header::CONTENT_TYPE, kind);
        let body = body.to_owned().into();
        self.client
            .send(&self.address, method, path, &headers, body, PATIENCE)
            .await
            .map(|reply| {
                let body = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
                (reply.status, body)
            })
            .map_err(|err| err.message)
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.send(Method::GET, path, "").await.expect("an answer");
        assert!(status.is_success(), "{path}: {status} {body}");
        body
    }

    async fn reindex(&self, parameters: &str, body: &Value) -> (StatusCode, Value) {
        let path = format!("/_reindex?refresh=true{parameters}");
        self.send(Method::POST, &path, &body.to_string())
            .await
            .expect("an answer")
    }

    fn logged(&self) -> String {
        std::fs::read_to_string(&self.log).expect("the log")
    }
}

/// A copy from `host` in batches of two.
fn copy_from(host: &str) -> Value {
    json!({
        "source": {"index": "logs", "size": 2, "remote": {
            "host": host, "username": "edge", "password": PASSWORD, "socket_timeout": "2s", "connect_timeout": "2s",
        }},
        "dest": {"index": "copy"},
    })
}

/// A copy of `total` documents from a remote with `fault`.
async fn copied(total: usize, fault: Fault) -> (Node, Source, (StatusCode, Value)) {
    let source = Source::new(total, fault);
    let host = format!("http://{}", source.serve().await);
    let node = Node::start(&[]).await;
    let answer = node.reindex("", &copy_from(&host)).await;
    (node, source, answer)
}

#[tokio::test]
async fn every_batch_is_copied_and_the_scroll_is_closed() {
    let (node, source, (status, body)) = copied(5, Fault::None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!((&body["total"], &body["created"]), (&json!(5), &json!(5)));
    assert_eq!(body["batches"], 3, "{body}");
    assert_eq!(node.get("/copy/_count").await["count"], 5);
    assert_eq!(
        source.asked(),
        [
            "GET /",
            "POST /logs/_search",
            "POST /_search/scroll",
            "POST /_search/scroll",
            "POST /_search/scroll",
            "DELETE /_search/scroll"
        ]
    );
}

#[tokio::test]
async fn elasticsearch_7_is_read_too() {
    let (node, _source, (status, body)) = copied(3, Fault::Elasticsearch7).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(node.get("/copy/_count").await["count"], 3);
}

#[tokio::test]
async fn max_docs_ends_the_copy_early() {
    let source = Source::new(9, Fault::None);
    let host = format!("http://{}", source.serve().await);
    let node = Node::start(&[]).await;
    let (status, body) = node.reindex("&max_docs=3", &copy_from(&host)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!((&body["total"], &body["created"]), (&json!(3), &json!(3)));
    assert_eq!(node.get("/copy/_count").await["count"], 3);
}

impl Node {
    /// Sets how often, and after which first pause, a remote is asked again.
    async fn set_patience(&self, retries: u32, first: &str) {
        let settings = json!({"persistent": {
            "reindex.remote.retry.max_count": retries,
            "reindex.remote.retry.initial_backoff": first,
        }});
        let settings = settings.to_string();
        let answer = self.send(Method::PUT, "/_cluster/settings", &settings);
        let (status, body) = answer.await.expect("an answer");
        assert_eq!(status, StatusCode::OK, "{body}");
    }
}

/// How often `source` was asked to search.
fn searches(source: &Source) -> usize {
    let asked = source.asked();
    let searches = asked.iter().filter(|asked| *asked == "POST /logs/_search");
    searches.count()
}

#[rstest]
#[case::once_is_not_enough(Fault::Down, 1, 503, 2)]
#[case::twice_is(Fault::Down, 2, 200, 3)]
#[case::a_refusal_is_final(Fault::Refusing, 2, 400, 1)]
#[tokio::test]
async fn a_remote_is_asked_again_as_often_as_the_setting_says(
    #[case] fault: Fault,
    #[case] retries: u32,
    #[case] expected: u16,
    #[case] asked: usize,
) {
    let source = Source::new(1, fault);
    let host = format!("http://{}", source.serve().await);
    let node = Node::start(&[]).await;
    node.set_patience(retries, "50ms").await;
    let (status, body) = node.reindex("", &copy_from(&host)).await;
    assert_eq!(status.as_u16(), expected, "{body}");
    assert_eq!(searches(&source), asked);
}

#[tokio::test]
async fn a_batch_that_the_remote_skips_is_a_failure() {
    let source = Source::new(5, Fault::Skipping);
    let host = format!("http://{}", source.serve().await);
    let node = Node::start(&[]).await;
    node.set_patience(1, "50ms").await;
    let (status, body) = node.reindex("", &copy_from(&host)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_eq!((&body["created"], &body["total"]), (&json!(3), &json!(5)));
    let reason = &body["failures"][0]["reason"]["reason"];
    let expected = "the remote failed on the way and gave out 3 of 5 documents";
    assert_eq!(reason, expected, "{body}");
}

/// The remote says what it is, stops, and is back a moment later.
#[tokio::test]
async fn a_remote_that_restarts_is_waited_for() {
    let node = Node::start(&[]).await;
    node.set_patience(20, "100ms").await;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("an address");
    let source = Source::new(3, Fault::None);
    let app = source.app();
    let remote = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("a connection");
        let mut request = [0; 4096];
        let read = stream.read(&mut request).await.expect("a request");
        assert!(request[..read].starts_with(b"GET / "));
        drop(listener);
        let body = r#"{"version":{"number":"3.10.1","distribution":"opensearch"}}"#;
        let answer = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        let sent = stream.write_all(answer.as_bytes()).await;
        sent.expect("an answer sent");
        drop(stream);
        tokio::time::sleep(Duration::from_millis(400)).await;
        let listener = TcpListener::bind(address).await.expect("bind again");
        axum::serve(listener, app).await
    });
    let host = format!("http://{address}");
    let (status, body) = node.reindex("", &copy_from(&host)).await;
    remote.abort();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["created"], 3);
    assert!(body["retries"]["search"].as_u64() > Some(0), "{body}");
}

#[tokio::test]
async fn a_busy_remote_is_asked_again() {
    let (_node, source, (status, body)) = copied(1, Fault::Busy).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["created"], 1);
    assert_eq!(body["retries"]["search"], 2);
    assert_eq!(searches(&source), 3);
}

#[rstest]
#[case::redirect(
    Fault::Redirect,
    500,
    "exception",
    "the remote answered the redirect [302 Found], which is not followed"
)]
#[case::silent(Fault::Silent, 500, "socket_timeout_exception", "2000 MILLISECONDS")]
#[case::page(
    Fault::Page,
    500,
    "exception",
    "Response didn't include supported Content-Type, remote is likely not an OpenSearch instance"
)]
#[case::old(
    Fault::Old,
    400,
    "illegal_argument_exception",
    "the remote runs Elasticsearch [6.8.23]: Edgewit reads from Elasticsearch 7 or later"
)]
#[case::no_source(
    Fault::NoSource,
    400,
    "illegal_argument_exception",
    "[logs][0] didn't store _source"
)]
#[tokio::test]
async fn a_remote_that_fails_is_an_error(
    #[case] fault: Fault,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let (node, _source, (answered, body)) = copied(1, fault).await;
    assert_eq!(answered.as_u16(), status, "{body}");
    assert_eq!(body["error"]["type"], kind, "{body}");
    assert_eq!(body["error"]["reason"], reason, "{body}");
    let (missing, _) = node
        .send(Method::GET, "/copy", "")
        .await
        .expect("an answer");
    assert_eq!(missing, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_search_that_gave_up_is_not_a_success() {
    let (_node, _source, (status, body)) = copied(1, Fault::TimedOut).await;
    assert_eq!(status, StatusCode::REQUEST_TIMEOUT, "{body}");
    assert_eq!(body["timed_out"], true);
    assert_eq!(body["created"], 0);
}

#[rstest]
#[case::listed(Fault::LostShard, "io_exception: the disk is gone")]
#[case::counted(Fault::MissingShard, "1 of 2 shards could not be searched")]
#[tokio::test]
async fn a_lost_shard_is_a_failure(#[case] fault: Fault, #[case] reason: &str) {
    let (_node, _source, (status, body)) = copied(1, fault).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_eq!(body["failures"][0]["reason"]["reason"], reason);
    assert_eq!(body["created"], 0);
}

#[tokio::test]
async fn the_password_is_in_no_log_no_task_and_no_answer() {
    let (node, _source, (status, copied)) = copied(3, Fault::None).await;
    assert_eq!(status, StatusCode::OK, "{copied}");
    let mut shown = copied.to_string();

    // A copy that waits for its remote is listed with its user only.
    let silent = format!("http://{}", Source::new(1, Fault::Silent).serve().await);
    let (_, started) = node
        .reindex("&wait_for_completion=false", &copy_from(&silent))
        .await;
    let task = started["task"].as_str().expect("a task");
    let listed = node.get("/_tasks?detailed=true&actions=*reindex").await;
    let listed = listed.to_string();
    assert!(
        listed.contains("username=edge password=<<>>][logs] to [copy]"),
        "{listed}"
    );
    shown += &listed;
    shown += &node
        .get(&format!("/_tasks/{task}?wait_for_completion=true"))
        .await
        .to_string();
    shown += &node.get("/_cluster/state").await.to_string();

    // Refusals: a wrong password, an unreachable remote, a host off the list, fields that do not fit.
    let good = format!("http://{}", Source::new(1, Fault::None).serve().await);
    let mut wrong = copy_from(&good);
    let other = format!("{PASSWORD}-wrong");
    wrong["source"]["remote"]["password"] = other.into();
    let mut unknown_field = copy_from(&good);
    unknown_field["source"]["remote"]["bogus"] = 1.into();
    let mut header = copy_from(&good);
    header["source"]["remote"]["headers"] = json!({"host": PASSWORD});
    let in_host = format!("http://edge:{PASSWORD}@127.0.0.1:9200");
    for (body, status) in [
        (wrong, 401),
        (unknown_field, 400),
        (header, 400),
        (copy_from(&in_host), 400),
        (copy_from("http://127.0.0.1:1"), 500),
        (copy_from("http://other.example:9200"), 400),
    ] {
        let (answered, body) = node.reindex("", &body).await;
        assert_eq!(answered.as_u16(), status, "{body}");
        shown += &body.to_string();
    }

    let logged = node.logged();
    assert!(logged.contains("listening on"), "{logged}");
    assert!(!logged.contains(PASSWORD), "{logged}");
    assert!(!logged.contains("ZWRnZTpjaGFuZ2VtZS1y"), "{logged}");
    assert!(!shown.contains(PASSWORD), "{shown}");
}

/// Serves `source` over HTTPS as `localhost`, and writes the certificate to `file`.
async fn serve_tls(source: &Source, file: &Path) -> String {
    let made = rcgen::generate_simple_self_signed(["localhost".to_owned()]).expect("a certificate");
    std::fs::write(file, made.cert.pem()).expect("write the certificate");
    let key = file.with_extension("key");
    std::fs::write(&key, made.signing_key.serialize_pem()).expect("write the key");
    let acceptor = edgewit::tls::acceptor(file, &key).expect("an acceptor");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("an address").port();
    let app = source.app();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (acceptor, app) = (acceptor.clone(), app.clone());
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(stream).await {
                    let service = hyper_util::service::TowerToHyperService::new(app);
                    let io = hyper_util::rt::TokioIo::new(stream);
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(io, service)
                        .await;
                }
            });
        }
    });
    format!("https://localhost:{port}")
}

#[tokio::test]
async fn https_needs_an_authority_that_is_known() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (one, other) = (dir.path().join("one.pem"), dir.path().join("other.pem"));
    let host = serve_tls(&Source::new(3, Fault::None), &one).await;
    let elsewhere = serve_tls(&Source::new(3, Fault::None), &other).await;
    let node = Node::start(&[("reindex.ssl.certificate_authorities", &one)]).await;

    let (status, body) = node.reindex("", &copy_from(&host)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["created"], 3);

    let (status, body) = node.reindex("", &copy_from(&elsewhere)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_eq!(body["error"]["type"], "s_s_l_exception", "{body}");

    // The certificate names `localhost`, not the address.
    let by_address = host.replace("localhost", "127.0.0.1");
    let (status, body) = node.reindex("", &copy_from(&by_address)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_eq!(body["error"]["type"], "s_s_l_exception", "{body}");
}
