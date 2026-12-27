//! `GET /_snapshot/{repository}/{snapshot}/{index}/_status` (ADR 0401). The compatibility tests cannot take a snapshot; the
//! errors are those of OpenSearch 3.10.1.

use std::sync::Arc;

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

/// A node whose snapshot `r/s` holds `a` in two shards and `b` in one.
async fn node() -> (TestServer, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    engine.repositories().allow(vec![dir.path().join("repo")]);
    let server = TestServer::new(edgewit::app(Arc::new(engine)));
    for (path, body) in [
        ("/a", json!({"settings": {"number_of_shards": 2}})),
        ("/b", json!({})),
        (
            "/_snapshot/r",
            json!({"type": "fs", "settings": {"location": "r"}}),
        ),
        ("/_snapshot/r/s?wait_for_completion=true", json!({})),
    ] {
        server.put(path).json(&body).await.assert_status_ok();
    }
    (server, dir)
}

#[rstest]
#[case::one("a", &["a"], 2)]
#[case::both("b,a", &["a", "b"], 3)]
#[case::all("_all", &["a", "b"], 3)]
#[case::one_missing("a,none?ignore_unavailable=true", &["a"], 2)]
#[case::only_missing("none?ignore_unavailable=true", &[], 0)]
#[tokio::test]
async fn it_shows_the_indices_named(
    #[case] indices: &str,
    #[case] expected: &[&str],
    #[case] shards: u64,
) {
    let (server, _dir) = node().await;
    let (names, query) = indices.split_once('?').unwrap_or((indices, ""));
    let path = format!("/_snapshot/r/s/{names}/_status?{query}");
    let status: Value = server.get(&path).await.json();
    let snapshot = &status["snapshots"][0];
    assert_eq!(snapshot["state"], "SUCCESS", "{status}");
    assert_eq!(snapshot["shards_stats"]["total"], shards);
    let shown = snapshot["indices"].as_object().unwrap().keys();
    assert_eq!(shown.collect::<Vec<_>>(), expected);
}

#[rstest]
#[case::missing("s/none", "none and possibly more indices")]
#[case::pattern("s/a*", "a* and possibly more indices")]
#[case::one_missing("s/a,none", "none")]
#[tokio::test]
async fn an_index_that_the_snapshot_lacks_is_an_error(#[case] path: &str, #[case] named: &str) {
    let (server, _dir) = node().await;
    let path = format!("/_snapshot/r/{path}/_status");
    let refused = server.get(&path).expect_failure().await;
    let reason = format!("no such index [{named}]");
    let error = json!({
        "type": "index_not_found_exception",
        "reason": reason,
        "index": named,
        "index_uuid": "_na_",
    });
    let mut whole = error.clone();
    whole["root_cause"] = json!([error]);
    whole["caused_by"] = json!({
        "type": "illegal_argument_exception",
        "reason": format!("indices [{named}] missing in snapshot [s] of repository [r]"),
    });
    refused.assert_json(&json!({"error": whole, "status": 404}));
}

#[rstest]
#[case::missing("none", "[r:none] is missing")]
#[case::pattern("*", "[r:*] is missing")]
#[tokio::test]
async fn the_snapshot_is_named_in_full(#[case] snapshot: &str, #[case] reason: &str) {
    let (server, _dir) = node().await;
    let path = format!("/_snapshot/r/{snapshot}/a/_status");
    let refused = server.get(&path).expect_failure().await;
    assert_eq!(refused.status_code(), 404);
    let error = &refused.json::<Value>()["error"];
    assert_eq!(error["type"], "snapshot_missing_exception");
    assert_eq!(error["reason"], reason);
}
