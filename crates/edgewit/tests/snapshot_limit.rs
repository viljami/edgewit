//! `snapshot.max_concurrent_operations` (ADR 0471). OpenSearch's answers were read from 3.10.1 with a `path.repo`, which
//! the server that the compat tests compare with has not.

use std::{path::Path, sync::Arc};

use axum_test::TestServer;
use edgewit_core::{
    catalog::Catalog,
    engine::Engine,
    snapshot::{layout, store::FsStore},
};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

/// A node with the repositories `one` and `two`, the snapshot `done` in `one`, and a snapshot that runs in `two`.
async fn node() -> (TestServer, [TempDir; 2]) {
    let [data, repo] = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let catalog = Arc::new(Catalog::open(data.path()).unwrap());
    let engine = Engine::new(catalog, data.path(), 15 << 20);
    engine.recover().unwrap();
    engine.repositories().allow(vec![repo.path().to_owned()]);
    let server = TestServer::new(edgewit::app(Arc::new(engine)));
    let document = json!({"n": 1});
    let written = server.put("/logs/_doc/1").json(&document).await;
    written.assert_status_success();
    for name in ["one", "two"] {
        let body = json!({"type": "fs", "settings": {"location": name}});
        let made = server.put(&format!("/_snapshot/{name}")).json(&body).await;
        made.assert_status_ok();
    }
    let done = "/_snapshot/one/done?wait_for_completion=true";
    server.put(done).await.assert_status_ok();
    run(&repo.path().join("two"));
    (server, [data, repo])
}

/// Writes the description of a snapshot whose shards are not written yet.
fn run(repository: &Path) {
    let running = layout::Info {
        snapshot: "running".to_owned(),
        uuid: "test-uuid".to_owned(),
        indices: [].into(),
        include_global_state: false,
        metadata: None,
        start_time_in_millis: 1,
        end_time_in_millis: 1,
        shards_total: 1,
        shards_failed: 0,
        in_progress: true,
        taker: None,
    };
    layout::write_info(&FsStore::new(repository), &running).unwrap();
}

async fn limit(server: &TestServer, most: Value) {
    let body = json!({"persistent": {"snapshot.max_concurrent_operations": most}});
    let set = server.put("/_cluster/settings").json(&body).await;
    set.assert_status_ok();
}

#[rstest]
#[case::create("PUT", "/_snapshot/one/next", "one:next")]
#[case::clone("PUT", "/_snapshot/one/done/_clone/next", "one:next")]
#[case::delete("DELETE", "/_snapshot/one/done", "one:done")]
#[tokio::test]
async fn no_more_snapshots_run_than_may(
    #[case] method: &str,
    #[case] path: &str,
    #[case] whose: &str,
) {
    let (server, _dirs) = node().await;
    let ask = || async {
        let request = server.method(method.parse().unwrap(), path);
        request.json(&json!({"indices": "logs"})).await
    };
    limit(&server, json!(1)).await;
    let refused = ask().await;
    assert_eq!(refused.status_code(), 409);
    let error = refused.json::<Value>()["error"].clone();
    assert_eq!(error["type"], "concurrent_snapshot_execution_exception");
    let reason = format!(
        "[{whose}] Cannot start another operation, already running [1] operations and the current limit for concurrent \
         snapshot operations is set to [1]"
    );
    assert_eq!(error["reason"], reason);

    limit(&server, json!(2)).await;
    ask().await.assert_status_ok();
}

/// What is wrong with the request itself is said first.
#[tokio::test]
async fn a_missing_snapshot_is_missing_at_the_limit_too() {
    let (server, _dirs) = node().await;
    limit(&server, json!(1)).await;
    let answer = server.delete("/_snapshot/one/nope").await;
    assert_eq!(answer.status_code(), 404);
}
