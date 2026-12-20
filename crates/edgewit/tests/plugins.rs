//! Sidecar plugins (ADR 0051), through the built binary: `plugins.sidecars` sends `/_plugins/<name>` to a separate
//! process after the security layer signed the caller in and checked `cluster:admin/edgewit/plugins/<name>/…`.
//!
//! A stub sidecar answers every request with what it received. Every password here is fake.

use std::{fmt::Write as _, net::SocketAddr, process::Stdio, time::Duration};

use axum::{
    Json, Router,
    body::Bytes,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::IntoResponse,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    process::{Child, Command},
    time::{Instant, sleep, timeout},
};

/// The `admin` password, set on the first start.
const ADMIN_PASSWORD: &str = "changeme-Correct-Horse-7";

/// The password of the users the tests create.
const PASSWORD: &str = "changeme-Battery-Staple-9";

const DEADLINE: Duration = Duration::from_secs(10);

/// What the stub sidecar answers: 201, a header of its own, and what it received.
async fn echo(method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> impl IntoResponse {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let received = json!({
        "method": method.as_str(),
        "path": uri.path_and_query().map(axum::http::uri::PathAndQuery::as_str),
        "user": header("x-edgewit-user"),
        "roles": header("x-edgewit-roles"),
        "authorization": header("authorization"),
        "cookie": header("cookie"),
        "custom": header("x-custom"),
        "body": String::from_utf8_lossy(&body),
    });
    (StatusCode::CREATED, [("x-sidecar", "echo")], Json(received))
}

/// Starts the stub sidecar; returns its address.
async fn sidecar() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind sidecar");
    let address = listener.local_addr().expect("sidecar address");
    tokio::spawn(async move {
        axum::serve(listener, Router::new().fallback(echo))
            .await
            .expect("serve sidecar");
    });
    address
}

/// A port nothing listens on now; another process may take it later.
async fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    listener.local_addr().expect("address").port()
}

/// The running binary, its address and its data directory.
struct Server {
    _child: Child,
    address: SocketAddr,
    _data: TempDir,
}

/// Starts Edgewit with `_echo` at the stub, `_down` at port 1 (where nothing listens), and `extra` environment
/// variables. A free port can be taken by a test running alongside before Edgewit binds it, so a start that fails
/// tries another port, and the node's name tells it from another test's server.
async fn server(extra: &[(&str, &str)]) -> Server {
    let echo = sidecar().await;
    let sidecars = format!("_echo=http://{echo},_down=http://127.0.0.1:1");
    for _ in 0..5 {
        let data = tempfile::tempdir().expect("data dir");
        let address = SocketAddr::from(([127, 0, 0, 1], free_port().await));
        let name = format!("plugins-{}", address.port());
        let mut child = Command::new(env!("CARGO_BIN_EXE_edgewit"))
            .env_clear()
            .env("EDGEWIT_DATA_DIR", data.path())
            .env("EDGEWIT_BIND", address.to_string())
            .env("EDGEWIT_NODE__NAME", &name)
            .env("EDGEWIT_PLUGINS__SIDECARS", &sidecars)
            .env("EDGEWIT_INITIAL_ADMIN_PASSWORD", ADMIN_PASSWORD)
            .envs(extra.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn edgewit");
        if serves(&mut child, address, &name).await {
            return Server {
                _child: child,
                address,
                _data: data,
            };
        }
    }
    panic!("edgewit did not start");
}

/// Whether `child` answers on `address`, as the node `name`, rather than exiting or leaving the port to another
/// process.
async fn serves(child: &mut Child, address: SocketAddr, name: &str) -> bool {
    let start = Instant::now();
    while start.elapsed() < DEADLINE {
        if child.try_wait().expect("child status").is_some() {
            return false;
        }
        if let Some(raw) = probe(address).await {
            return raw.contains(&format!("\"name\":\"{name}\""));
        }
        sleep(Duration::from_millis(50)).await;
    }
    false
}

/// `GET /` as `admin` on `address`, if something answers there.
async fn probe(address: SocketAddr) -> Option<String> {
    let mut stream = TcpStream::connect(address).await.ok()?;
    let request = format!(
        "GET / HTTP/1.0\r\nauthorization: {}\r\n\r\n",
        basic("admin", ADMIN_PASSWORD)
    );
    stream.write_all(request.as_bytes()).await.ok()?;
    let mut raw = Vec::new();
    timeout(DEADLINE, stream.read_to_end(&mut raw))
        .await
        .ok()?
        .ok()?;
    Some(String::from_utf8_lossy(&raw).into_owned())
}

/// An answer: status, headers in lower case, body.
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("not JSON: {}", self.body))
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Sends `method target` with `headers` and `body` as HTTP/1.0, so the answer ends when the connection closes.
async fn send(
    address: SocketAddr,
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Answer {
    let mut stream = TcpStream::connect(address).await.expect("connect");
    let mut request = format!("{method} {target} HTTP/1.0\r\nhost: localhost\r\n");
    for (name, value) in headers {
        let _ = write!(request, "{name}: {value}\r\n");
    }
    if !body.is_empty() {
        let _ = write!(
            request,
            "content-type: application/json\r\ncontent-length: {}\r\n",
            body.len()
        );
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut raw = Vec::new();
    timeout(DEADLINE, stream.read_to_end(&mut raw))
        .await
        .expect("answer in time")
        .expect("read");
    let raw = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = raw.split_once("\r\n\r\n").expect("a head");
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .expect("a status");
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    Answer {
        status,
        headers,
        body: body.to_owned(),
    }
}

fn basic(user: &str, password: &str) -> String {
    format!("Basic {}", STANDARD.encode(format!("{user}:{password}")))
}

/// As `admin`.
async fn admin(server: &Server, method: &str, target: &str, body: &str) -> Answer {
    let auth = basic("admin", ADMIN_PASSWORD);
    send(
        server.address,
        method,
        target,
        &[("authorization", &auth)],
        body,
    )
    .await
}

/// Creates the user `reader`, who may only read from `_echo`.
async fn reader(server: &Server) {
    let role = json!({"cluster_permissions": ["cluster:admin/edgewit/plugins/_echo/read"]});
    let user = json!({"password": PASSWORD});
    let mapping = json!({"users": ["reader"]});
    for (target, body) in [
        ("/_plugins/_security/api/roles/echo_reader", role),
        ("/_plugins/_security/api/internalusers/reader", user),
        ("/_plugins/_security/api/rolesmapping/echo_reader", mapping),
    ] {
        let answer = admin(server, "PUT", target, &body.to_string()).await;
        assert!(answer.status < 300, "{target}: {}", answer.body);
    }
}

#[tokio::test]
async fn forwards_a_request_as_it_came() {
    let server = server(&[]).await;
    let auth = basic("admin", ADMIN_PASSWORD);
    let answer = send(
        server.address,
        "POST",
        "/_plugins/_echo/monitors/m1?refresh=true",
        &[
            ("authorization", &auth),
            ("cookie", "session=test-cookie"),
            ("x-custom", "kept"),
        ],
        r#"{"name":"m1"}"#,
    )
    .await;
    assert_eq!(answer.status, 201, "{}", answer.body);
    assert_eq!(answer.header("x-sidecar"), Some("echo"));
    assert_eq!(
        answer.json(),
        json!({
            "method": "POST",
            "path": "/_plugins/_echo/monitors/m1?refresh=true",
            "user": "admin",
            "roles": "all_access",
            "authorization": null,
            "cookie": null,
            "custom": "kept",
            "body": r#"{"name":"m1"}"#,
        })
    );
}

#[tokio::test]
async fn forwards_the_plugin_root() {
    let server = server(&[]).await;
    let answer = admin(&server, "GET", "/_plugins/_echo", "").await;
    assert_eq!(answer.status, 201, "{}", answer.body);
    assert_eq!(answer.json()["path"], "/_plugins/_echo");
}

#[tokio::test]
async fn replaces_identity_headers_a_caller_sends() {
    let server = server(&[]).await;
    let auth = basic("admin", ADMIN_PASSWORD);
    let answer = send(
        server.address,
        "GET",
        "/_plugins/_echo/x",
        &[
            ("authorization", &auth),
            ("x-edgewit-user", "someone-else"),
            ("x-edgewit-roles", "all_access,more"),
        ],
        "",
    )
    .await;
    assert_eq!(answer.json()["user"], "admin");
    assert_eq!(answer.json()["roles"], "all_access");
}

#[tokio::test]
async fn needs_credentials() {
    let server = server(&[]).await;
    let answer = send(server.address, "GET", "/_plugins/_echo/x", &[], "").await;
    assert_eq!(answer.status, 401);
}

#[tokio::test]
async fn reads_and_writes_need_their_own_permissions() {
    let server = server(&[]).await;
    reader(&server).await;
    let auth = basic("reader", PASSWORD);
    let read = send(
        server.address,
        "GET",
        "/_plugins/_echo/x",
        &[("authorization", &auth)],
        "",
    )
    .await;
    assert_eq!(read.status, 201, "{}", read.body);
    assert_eq!(read.json()["user"], "reader");
    assert_eq!(read.json()["roles"], "echo_reader");
    let write = send(
        server.address,
        "POST",
        "/_plugins/_echo/x",
        &[("authorization", &auth)],
        "{}",
    )
    .await;
    assert_eq!(write.status, 403);
    assert_eq!(write.json()["error"]["type"], "security_exception");
    let reason = write.json()["error"]["reason"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        reason.starts_with("no permissions for [cluster:admin/edgewit/plugins/_echo/write]"),
        "{reason}"
    );
}

#[tokio::test]
async fn leaves_other_paths_to_edgewit() {
    let server = server(&[]).await;
    let other = admin(&server, "GET", "/_plugins/_other/x", "").await;
    assert_ne!(other.header("x-sidecar"), Some("echo"));
    let sql = admin(
        &server,
        "POST",
        "/_plugins/_sql",
        r#"{"query":"SHOW TABLES LIKE %"}"#,
    )
    .await;
    assert_eq!(sql.status, 200, "{}", sql.body);
    assert_ne!(sql.header("x-sidecar"), Some("echo"));
}

#[tokio::test]
async fn answers_502_for_a_sidecar_that_is_down() {
    let server = server(&[]).await;
    let answer = admin(&server, "GET", "/_plugins/_down/x", "").await;
    assert_eq!(answer.status, 502);
    assert_eq!(
        answer.json()["error"]["type"],
        "plugin_unavailable_exception"
    );
    assert_eq!(
        answer.json()["error"]["reason"],
        "sidecar plugin [_down] is unavailable"
    );
}

#[tokio::test]
async fn forwards_without_identity_when_security_is_off() {
    let server = server(&[("DISABLE_SECURITY_PLUGIN", "true")]).await;
    let answer = send(server.address, "GET", "/_plugins/_echo/x", &[], "").await;
    assert_eq!(answer.status, 201, "{}", answer.body);
    assert_eq!(answer.json()["user"], Value::Null);
}

#[tokio::test]
async fn refuses_a_bad_entry_without_echoing_it() {
    let data = tempfile::tempdir().expect("data dir");
    let child = Command::new(env!("CARGO_BIN_EXE_edgewit"))
        .env_clear()
        .env("EDGEWIT_DATA_DIR", data.path())
        .env(
            "EDGEWIT_PLUGINS__SIDECARS",
            "_a=http://user:test-secret@a:1",
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn edgewit");
    let output = timeout(DEADLINE, child.wait_with_output())
        .await
        .expect("exits in time")
        .expect("output");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(
            "invalid config: plugins.sidecars (from EDGEWIT_PLUGINS__SIDECARS): sidecar [_a]"
        ),
        "{stderr}"
    );
    assert!(!stderr.contains("test-secret"), "{stderr}");
}
