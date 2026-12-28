//! OpenSearch's Python and JavaScript clients and Fluent Bit, each in its own container, write 1,000 events to an index
//! that does not exist yet (ADR 0124), with nothing set up in Edgewit first. Needs Docker, and containers that reach
//! `EDGEWIT_URL` over the host network.
//!
//! For runs without access to the package registries, `PYTHON_CLIENT` and `JS_CLIENT` name a `python3` and a directory
//! that have the clients installed already; no container starts then.

use std::{path::Path, time::Duration};

use edgewit_e2e::{base_url, pull};
use reqwest::{Method, Url};
use serde_json::Value;
use tokio::{
    process::Command,
    time::{Instant, sleep, timeout},
};

const PYTHON: &str = "python:3.13-alpine";
const NODE: &str = "node:22-alpine";
const FLUENT_BIT: &str = "fluent/fluent-bit:4.1.1";

/// The clients' pinned versions.
const OPENSEARCH_PY: &str = "opensearch-py==3.2.0";
const OPENSEARCH_JS: &str = "@opensearch-project/opensearch@3.10.0";

/// Pulling the image and installing the client included.
const BUDGET: Duration = Duration::from_mins(5);

const EVENTS: u64 = 1000;

/// The directory of this test, with the clients' scripts.
fn scripts() -> String {
    format!("{}/tests/clients", env!("CARGO_MANIFEST_DIR"))
}

async fn run(program: &str, args: &[&str]) {
    let output = timeout(BUDGET, Command::new(program).args(args).output())
        .await
        .expect("the client took too long")
        .unwrap_or_else(|err| panic!("run {program}: {err}"));
    assert!(
        output.status.success(),
        "{program} {args:?}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// `docker run` of `image` on the host network with the scripts in `/scripts`.
async fn in_container(image: &str, args: &[&str]) {
    pull(image);
    let mount = format!("{}:/scripts:ro", scripts());
    let docker = ["run", "--rm", "--network", "host", "-v", &mount, image];
    run("docker", &[&docker, args].concat()).await;
}

async fn send(method: Method, path: &str) -> Value {
    let request = reqwest::Client::new().request(method, format!("{}{path}", base_url()));
    let response = request.send().await.unwrap();
    response.json().await.unwrap()
}

/// Waits until `index` holds every event, then deletes it.
async fn assert_complete(index: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let answer = send(Method::GET, &format!("/{index}/_refresh")).await;
        assert!(
            answer["status"].is_null() || answer["status"] == 404,
            "{answer}"
        );
        let answer = send(Method::GET, &format!("/{index}/_count")).await;
        if answer["count"] == EVENTS {
            break;
        }
        assert!(Instant::now() < deadline, "{index}: {answer}");
        sleep(Duration::from_millis(200)).await;
    }
    let answer = send(Method::DELETE, &format!("/{index}")).await;
    assert_eq!(answer["acknowledged"], true, "{answer}");
}

fn index(client: &str) -> String {
    format!("client-{client}-{}", std::process::id())
}

#[tokio::test]
async fn opensearch_py_writes_to_a_missing_index() {
    let index = index("python");
    let url = base_url();

    if let Ok(python) = std::env::var("PYTHON_CLIENT") {
        run(&python, &[&format!("{}/write.py", scripts()), &url, &index]).await;
    } else {
        let command =
            format!("pip install -q {OPENSEARCH_PY} && python /scripts/write.py {url} {index}");
        in_container(PYTHON, &["sh", "-c", &command]).await;
    }

    assert_complete(&index).await;
}

#[tokio::test]
async fn opensearch_js_writes_to_a_missing_index() {
    let index = index("js");
    let url = base_url();

    if let Ok(dir) = std::env::var("JS_CLIENT") {
        // Node looks for modules next to the script.
        let script = Path::new(&dir).join("write.js");
        std::fs::copy(format!("{}/write.js", scripts()), &script).unwrap();
        run("node", &[&script.to_string_lossy(), &url, &index]).await;
    } else {
        let command = format!(
            "mkdir /app && cd /app && npm install --silent {OPENSEARCH_JS} && cp /scripts/write.js . && node \
             write.js {url} {index}"
        );
        in_container(NODE, &["sh", "-c", &command]).await;
    }

    assert_complete(&index).await;
}

#[tokio::test]
async fn fluent_bit_writes_to_a_missing_index() {
    let index = index("fluent-bit");
    let url = Url::parse(&base_url()).unwrap();
    let host = format!("Host={}", url.host_str().unwrap());
    let port = format!("Port={}", url.port_or_known_default().unwrap());
    let index_name = format!("Index={index}");
    let samples = format!("samples={EVENTS}");
    pull(FLUENT_BIT);
    // `-o exit` would stop it before the last flush: it stops when its container is removed.
    let output = Command::new("docker")
        .args(["run", "-d", "--network", "host", FLUENT_BIT])
        .args(["/fluent-bit/bin/fluent-bit", "-f", "1", "-i", "dummy"])
        .args([
            "-p",
            r#"dummy={"message":"event"}"#,
            "-p",
            &samples,
            "-p",
            "rate=500",
        ])
        .args(["-o", "opensearch", "-m", "*", "-p", &host, "-p", &port])
        .args(["-p", &index_name, "-p", "Suppress_Type_Name=On"])
        .output()
        .await
        .expect("run docker");
    assert!(
        output.status.success(),
        "docker run: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let container = Container(String::from_utf8(output.stdout).unwrap().trim().to_owned());

    assert_complete(&index).await;
    drop(container);
}

/// A container removed on drop, so a failing test leaves nothing behind.
struct Container(String);

impl Drop for Container {
    fn drop(&mut self) {
        let _ = std::process::Command::new("docker")
            .args(["rm", "-f", &self.0])
            .output();
    }
}
