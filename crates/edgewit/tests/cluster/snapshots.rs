//! Snapshots in a cluster (ADR 0025): every data node writes its own primaries into a shared `fs` repository, and
//! restoring creates the indices through the manager and writes their documents back over the cluster.

use http::{Method, StatusCode};
use serde_json::Value;

use super::{Cluster, REPLICATED};

async fn ok(cluster: &Cluster, at: usize, method: Method, path: &str, body: Option<&str>) -> Value {
    let (status, answer) = cluster.call(at, method.clone(), path, body).await;
    assert_eq!(status, StatusCode::OK, "{method} {path}: {answer}");
    answer
}

#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_of_every_primary_restores_on_any_node() {
    let cluster = Cluster::start_with(|dir| {
        vec![(
            "EDGEWIT_PATH__REPO".to_owned(),
            dir.join("repo").to_string_lossy().into_owned(),
        )]
    })
    .await;
    let coordinator = cluster.logs(REPLICATED).await;

    ok(
        &cluster,
        coordinator,
        Method::PUT,
        "/_snapshot/backups",
        Some(r#"{"type":"fs","settings":{"location":"b"}}"#),
    )
    .await;
    let repositories = ok(&cluster, 1, Method::GET, "/_snapshot", None).await;
    assert_eq!(repositories["backups"]["type"], "fs", "{repositories}");

    let taken = ok(
        &cluster,
        coordinator,
        Method::PUT,
        "/_snapshot/backups/first?wait_for_completion=true",
        None,
    )
    .await;
    assert_eq!(taken["snapshot"]["state"], "SUCCESS", "{taken}");
    assert_eq!(taken["snapshot"]["shards"]["successful"], 3, "{taken}");
    // Every node checks the shared repository; the status counts the shards each data node wrote.
    let verified = ok(
        &cluster,
        2,
        Method::POST,
        "/_snapshot/backups/_verify",
        None,
    )
    .await;
    assert_eq!(
        verified["nodes"].as_object().map(serde_json::Map::len),
        Some(4),
        "{verified}"
    );
    let status = ok(
        &cluster,
        1,
        Method::GET,
        "/_snapshot/backups/first/_status",
        None,
    )
    .await;
    assert_eq!(
        status["snapshots"][0]["shards_stats"]["done"], 3,
        "{status}"
    );
    let listed = ok(&cluster, 2, Method::GET, "/_snapshot/backups/first", None).await;
    assert_eq!(
        listed["snapshots"][0]["indices"],
        serde_json::json!(["logs"]),
        "{listed}"
    );

    snapshot_in_background(&cluster, coordinator).await;
    global_state_restores_everywhere(&cluster).await;

    let (status, refused) = cluster
        .call(
            coordinator,
            Method::POST,
            "/_snapshot/backups/first/_restore",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{refused}");
    assert_eq!(refused["error"]["type"], "snapshot_restore_exception");

    ok(&cluster, coordinator, Method::DELETE, "/logs", None).await;
    let restored = ok(
        &cluster,
        coordinator,
        Method::POST,
        "/_snapshot/backups/first/_restore?wait_for_completion=true",
        None,
    )
    .await;
    assert_eq!(
        restored["snapshot"]["indices"],
        serde_json::json!(["logs"]),
        "{restored}"
    );
    cluster
        .wait(
            coordinator,
            "/_cluster/health?wait_for_status=green&timeout=1s",
            |health| health["status"] == "green",
        )
        .await;
    for at in 0..4 {
        let count = ok(&cluster, at, Method::GET, "/logs/_count", None).await;
        assert_eq!(count["count"], 10, "node {at}: {count}");
    }
}

/// Without waiting the answer comes once the snapshot is started; it finishes in the background, and any node sees it.
async fn snapshot_in_background(cluster: &Cluster, coordinator: usize) {
    let accepted = ok(
        cluster,
        coordinator,
        Method::PUT,
        "/_snapshot/backups/later",
        None,
    )
    .await;
    assert_eq!(accepted, serde_json::json!({"accepted": true}));
    cluster
        .wait(3, "/_snapshot/backups/later", |listed| {
            listed["snapshots"][0]["state"] == "SUCCESS"
        })
        .await;
}

/// A restore of the global state from any node reaches every node: the manager writes and publishes it.
async fn global_state_restores_everywhere(cluster: &Cluster) {
    let pipeline = Some(r#"{"processors":[{"set":{"field":"t","value":"x"}}]}"#);
    ok(cluster, 0, Method::PUT, "/_ingest/pipeline/tag", pipeline).await;
    let only_state = Some(r#"{"indices":"nothing*","include_global_state":true}"#);
    ok(
        cluster,
        1,
        Method::PUT,
        "/_snapshot/backups/global?wait_for_completion=true",
        only_state,
    )
    .await;
    ok(cluster, 2, Method::DELETE, "/_ingest/pipeline/tag", None).await;
    for at in 0..4 {
        ok(
            cluster,
            at,
            Method::POST,
            "/_snapshot/backups/global/_restore?wait_for_completion=true",
            only_state,
        )
        .await;
        for other in 0..4 {
            ok(cluster, other, Method::GET, "/_ingest/pipeline/tag", None).await;
        }
        ok(cluster, at, Method::DELETE, "/_ingest/pipeline/tag", None).await;
    }
}

/// A restored index is the one in the snapshot: no template adds to it, and no pipeline runs over its documents again.
#[tokio::test(flavor = "multi_thread")]
async fn a_restored_index_is_the_one_in_the_snapshot() {
    let cluster = Cluster::start_with(|dir| {
        let repo = dir.join("repo").to_string_lossy().into_owned();
        vec![("EDGEWIT_PATH__REPO".to_owned(), repo)]
    })
    .await;
    let at = cluster.logs(REPLICATED).await;
    let restored = r#"{"rename_pattern":"logs","rename_replacement":"back"}"#;
    for (method, path, body) in [
        (
            Method::PUT,
            "/_ingest/pipeline/mark",
            r#"{"processors":[{"set":{"field":"tag","value":"marked"}}]}"#,
        ),
        (
            Method::PUT,
            "/logs/_settings",
            r#"{"index.default_pipeline":"mark"}"#,
        ),
        (
            Method::PUT,
            "/_index_template/back",
            r#"{"index_patterns":["back"],"template":{"aliases":{"from-template":{}}}}"#,
        ),
        (
            Method::PUT,
            "/_snapshot/backups",
            r#"{"type":"fs","settings":{"location":"b"}}"#,
        ),
        (
            Method::PUT,
            "/_snapshot/backups/one?wait_for_completion=true",
            "{}",
        ),
        (
            Method::POST,
            "/_snapshot/backups/one/_restore?wait_for_completion=true",
            restored,
        ),
        (Method::POST, "/back/_refresh", ""),
    ] {
        ok(
            &cluster,
            at,
            method,
            path,
            (!body.is_empty()).then_some(body),
        )
        .await;
    }
    let back = &cluster.get(at, "/back").await["back"];
    assert_eq!(back["aliases"], serde_json::json!({}), "{back}");
    assert_eq!(
        back["settings"]["index"]["default_pipeline"], "mark",
        "{back}"
    );
    let marked = cluster.get(at, "/back/_count?q=tag:marked").await;
    assert_eq!(marked["count"], 0, "{marked}");
    let all = cluster.get(at, "/back/_count").await;
    assert_eq!(all["count"], 10, "{all}");
}
