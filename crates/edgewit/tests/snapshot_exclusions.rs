//! Exclusions among the indices of a snapshot, a clone and a restore (ADR 0360).

use std::sync::Arc;

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use serde_json::{Value, json};

/// As OpenSearch, a snapshot reads its `indices` as an index expression; a clone and a restore take exclusions out last,
/// wherever they stand.
#[tokio::test]
async fn exclusions_leave_indices_out() {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let engine = Engine::new(
        Arc::new(Catalog::open(data.path()).unwrap()),
        data.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    engine.repositories().allow(vec![repo.path().to_owned()]);
    let server = TestServer::new(edgewit::app(Arc::new(engine)));
    for name in ["logs", "lost", "other"] {
        server.put(&format!("/{name}")).await.assert_status_ok();
    }
    server
        .put("/_snapshot/backups")
        .json(&json!({"type": "fs", "settings": {"location": "nightly"}}))
        .await
        .assert_status_ok();
    let held = async |name: &str| {
        let listed: Value = server
            .get(&format!("/_snapshot/backups/{name}"))
            .await
            .json();
        listed["snapshots"][0]["indices"].clone()
    };
    for (name, indices, expected) in [
        ("listed", json!(["*", "-lo*"]), json!(["other"])),
        ("text", json!("lo*,other,-lost"), json!(["logs", "other"])),
        ("every", json!("*"), json!(["logs", "lost", "other"])),
    ] {
        server
            .put(&format!(
                "/_snapshot/backups/{name}?wait_for_completion=true"
            ))
            .json(&json!({"indices": indices}))
            .await
            .assert_status_ok();
        assert_eq!(held(name).await, expected, "{name}");
    }

    server
        .put("/_snapshot/backups/every/_clone/copy")
        .json(&json!({"indices": "-lost,*"}))
        .await
        .assert_status_ok();
    assert_eq!(held("copy").await, json!(["logs", "other"]));

    for (indices, expected) in [
        ("lo*,-logs", json!(["new-lost"])),
        ("-lo*", json!(["new-other"])),
        ("logs,lost,-lost", json!(["new-logs"])),
    ] {
        let body = json!({
            "indices": indices, "rename_pattern": "^", "rename_replacement": "new-",
            "include_aliases": false,
        });
        let restored: Value = server
            .post("/_snapshot/backups/every/_restore?wait_for_completion=true")
            .json(&body)
            .await
            .json();
        assert_eq!(restored["snapshot"]["indices"], expected, "{restored}");
    }
    let body = json!({"indices": "lo*,-none"});
    let refused = server
        .post("/_snapshot/backups/every/_restore")
        .json(&body)
        .expect_failure();
    let refused: Value = refused.await.json();
    assert_eq!(refused["error"]["type"], "snapshot_restore_exception");
}
