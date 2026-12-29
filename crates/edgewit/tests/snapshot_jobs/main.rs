//! Jobs that take snapshots through the node's own API, on the test's clock: snapshot management policies
//! (ADR 0072), ISM's snapshot action (ADR 0073) the actions that change an index (ADR 0152)
//! and the disk budget (ADR 0165).

mod actions;
mod budget;
mod history;
mod ism;
mod ism_change;
mod jobs;
mod sm;
mod streams;

use std::{path::PathBuf, sync::Arc};

use axum::Router;
use axum_test::TestServer;
use edgewit::sm_jobs::ForceMerges;
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};
use tempfile::TempDir;

/// A recovered node with the `fs` repository `backups` and the empty index `logs`.
pub(crate) struct Node {
    engine: Arc<Engine>,
    app: Router,
    /// What the node is beside its indices, such as its channels.
    pub(crate) state: Arc<edgewit::node::Node>,
    pub(crate) merges: Arc<ForceMerges>,
    pub(crate) server: TestServer,
    /// The bytes ISM finds free on a disk of 1 TiB, instead of the real disk.
    pub(crate) free: Option<u64>,
    dirs: (TempDir, TempDir),
}

impl Node {
    /// The engine and the API, for a job's blocking tick.
    pub(crate) fn parts(&self) -> (Arc<Engine>, Router) {
        (Arc::clone(&self.engine), self.app.clone())
    }

    pub(crate) fn data_dir(&self) -> PathBuf {
        self.dirs.0.path().to_owned()
    }
}

pub(crate) async fn node() -> Node {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let engine = Arc::new(Engine::new(
        Arc::new(Catalog::open(data.path()).unwrap()),
        data.path(),
        15 << 20,
    ));
    engine.recover().unwrap();
    engine.repositories().allow(vec![repo.path().to_owned()]);
    let state = Arc::new(edgewit::node::Node {
        data_dir: data.path().to_owned(),
        ..edgewit::node::Node::default()
    });
    let app = edgewit::app_with(Arc::clone(&engine), Arc::clone(&state));
    let server = TestServer::new(app.clone());
    server
        .put("/_snapshot/backups")
        .json(&json!({"type": "fs", "settings": {"location": "b"}}))
        .await
        .assert_status_ok();
    server.put("/logs").await.assert_status_ok();
    Node {
        engine,
        app,
        state,
        merges: Arc::default(),
        server,
        free: None,
        dirs: (data, repo),
    }
}

/// Every snapshot of `backups`.
pub(crate) async fn snapshots(node: &Node) -> Vec<Value> {
    let listed: Value = node.server.get("/_snapshot/backups/_all").await.json();
    listed["snapshots"].as_array().cloned().unwrap_or_default()
}

/// Waits until no snapshot of the repository is running.
pub(crate) async fn settled(node: &Node) {
    for _ in 0..200 {
        if snapshots(node)
            .await
            .iter()
            .all(|snapshot| snapshot["state"] != "IN_PROGRESS")
        {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("a snapshot never finished");
}
