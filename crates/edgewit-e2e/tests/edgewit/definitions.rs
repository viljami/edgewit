//! Index definition files on the released image (spec §6, Q9): created at startup, added fields applied on the next
//! start, a conflicting change stops the server, and the API cannot delete a defined index.
//!
//! Each test starts its own container from `EDGEWIT_IMAGE`, with the definitions mounted read-only at `/defs`.

use std::{
    fs::{self, Permissions},
    os::unix::fs::PermissionsExt,
};

use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::container::Container;

/// A definitions directory the container's unprivileged user can read.
struct Definitions(TempDir);

impl Definitions {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::set_permissions(dir.path(), Permissions::from_mode(0o755)).expect("chmod dir");
        Self(dir)
    }

    fn write(&self, name: &str, body: &Value) {
        let file = self.0.path().join(format!("{name}.json"));
        fs::write(&file, body.to_string()).expect("write definition");
        fs::set_permissions(&file, Permissions::from_mode(0o644)).expect("chmod definition");
    }

    async fn start(&self) -> Container {
        let mount = format!("{}:/defs:ro", self.0.path().display());
        Container::start(
            &[
                "-v",
                &mount,
                "-e",
                "EDGEWIT_INDEX_DEFINITIONS_DIR=/defs",
                "-p",
                "127.0.0.1::9200",
            ],
            &[],
        )
        .await
    }
}

fn logs_definition(properties: &Value) -> Value {
    json!({ "settings": { "refresh_interval": "5s" }, "mappings": { "properties": properties } })
}

async fn base(container: &Container) -> String {
    assert_eq!(container.wait_for_root(9200).await, 200);
    format!("http://127.0.0.1:{}", container.host_port(9200).await)
}

async fn properties(base: &str, index: &str) -> Value {
    let body: Value = reqwest::get(format!("{base}/{index}/_mapping"))
        .await
        .expect("get mapping")
        .json()
        .await
        .expect("mapping json");
    body[index]["mappings"]["properties"].clone()
}

#[tokio::test]
async fn a_defined_index_is_created_at_startup_and_cannot_be_deleted() {
    let defs = Definitions::new();
    defs.write(
        "logs",
        &logs_definition(&json!({ "level": { "type": "keyword" } })),
    );
    let container = defs.start().await;
    let base = base(&container).await;
    let client = Client::new();

    assert_eq!(
        properties(&base, "logs").await,
        json!({ "level": { "type": "keyword" } })
    );
    let delete = client
        .delete(format!("{base}/logs"))
        .send()
        .await
        .expect("delete");
    assert_eq!(delete.status(), StatusCode::BAD_REQUEST);
    let error: Value = delete.json().await.expect("error json");
    assert_eq!(error["error"]["type"], "illegal_argument_exception");
    assert_eq!(
        error["error"]["reason"],
        "index [logs] is defined by a file in index_definitions_dir and cannot be deleted"
    );
    let wildcard = client
        .delete(format!("{base}/*"))
        .send()
        .await
        .expect("delete *");
    assert_eq!(wildcard.status(), StatusCode::BAD_REQUEST);
    assert_eq!(properties(&base, "logs").await["level"]["type"], "keyword");

    let other = client
        .put(format!("{base}/other"))
        .send()
        .await
        .expect("create");
    assert_eq!(other.status(), StatusCode::OK);
    let deleted = client
        .delete(format!("{base}/other"))
        .send()
        .await
        .expect("delete");
    assert_eq!(
        deleted.status(),
        StatusCode::OK,
        "an index from the API stays deletable"
    );
}

#[tokio::test]
async fn an_added_field_is_applied_and_a_changed_type_stops_startup() {
    let defs = Definitions::new();
    defs.write(
        "logs",
        &logs_definition(&json!({ "level": { "type": "keyword" } })),
    );
    let container = defs.start().await;
    base(&container).await;

    container.docker("stop", &[]).await;
    defs.write(
        "logs",
        &logs_definition(&json!({ "level": { "type": "keyword" }, "code": { "type": "long" } })),
    );
    container.docker("start", &[]).await;
    let base = base(&container).await;
    assert_eq!(
        properties(&base, "logs").await,
        json!({ "code": { "type": "long" }, "level": { "type": "keyword" } })
    );

    container.docker("stop", &[]).await;
    defs.write(
        "logs",
        &logs_definition(&json!({ "level": { "type": "long" } })),
    );
    container.docker("start", &[]).await;
    let code = container.docker("wait", &[]).await;

    let logs = container.logs().await;
    assert_eq!(code.trim(), "1", "{logs}");
    assert!(
        logs.contains("/defs/logs.json") && logs.contains("[level]"),
        "the error should name the file and the field:\n{logs}"
    );
}
