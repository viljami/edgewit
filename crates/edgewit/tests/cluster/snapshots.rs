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

/// A snapshot that a node takes ends when the node leaves the cluster, and one that its earlier run took ended with that
/// run (ADR 0171).
#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_ends_when_the_node_that_takes_it_leaves() {
    let mut cluster = Cluster::start_with(|dir| {
        let repo = dir.join("repo").to_string_lossy().into_owned();
        vec![("EDGEWIT_PATH__REPO".to_owned(), repo)]
    })
    .await;
    let backups = r#"{"type":"fs","settings":{"location":"b"}}"#;
    ok(
        &cluster,
        0,
        Method::PUT,
        "/_snapshot/backups",
        Some(backups),
    )
    .await;
    ok(&cluster, 2, Method::PUT, "/a", None).await;
    let path = "/_snapshot/backups/one?wait_for_completion=true";
    ok(&cluster, 2, Method::PUT, path, None).await;
    // As a node leaves it that is killed before the first shard is in.
    let one = cluster.dir.path().join("repo/b/one");
    let bytes = std::fs::read(one.join("snapshot.json")).expect("description");
    let mut info: Value = serde_json::from_slice(&bytes).expect("JSON");
    info["in_progress"] = true.into();
    std::fs::write(one.join("snapshot.json"), info.to_string()).expect("description");
    std::fs::remove_dir_all(one.join("indices")).expect("shards");

    let state = async |cluster: &Cluster, at| {
        let found = ok(cluster, at, Method::GET, "/_snapshot/backups/one", None).await;
        found["snapshots"][0]["state"].clone()
    };
    assert_eq!(state(&cluster, 0).await, "IN_PROGRESS", "its node is there");
    cluster.stop(2).await;
    cluster.wait_for_nodes(0, 3).await;
    assert_eq!(state(&cluster, 0).await, "PARTIAL", "its node left");

    // The node comes back, and says itself that it is not at work on it any more.
    cluster.restart(2);
    cluster.wait_for_nodes(0, 4).await;
    let deadline = tokio::time::Instant::now() + super::SETTLE;
    while state(&cluster, 0).await != "PARTIAL" {
        assert!(tokio::time::Instant::now() < deadline, "still running");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn no_node_changes_a_read_only_repository() {
    let cluster = Cluster::start_with(|dir| {
        vec![(
            "EDGEWIT_PATH__REPO".to_owned(),
            dir.join("repo").to_string_lossy().into_owned(),
        )]
    })
    .await;
    cluster.logs(REPLICATED).await;
    let register = |read_only: bool| {
        format!(r#"{{"type":"fs","settings":{{"location":"b","readonly":{read_only}}}}}"#)
    };
    let (writable, read_only) = (register(false), register(true));
    let path = "/_snapshot/backups";
    ok(&cluster, 1, Method::PUT, path, Some(&writable)).await;
    let first = "/_snapshot/backups/first?wait_for_completion=true";
    ok(&cluster, 1, Method::PUT, first, None).await;
    ok(&cluster, 2, Method::PUT, path, Some(&read_only)).await;
    for at in 0..4 {
        cluster
            .wait(at, path, |shown| {
                shown["backups"]["settings"]["readonly"] == "true"
            })
            .await;
        let second = "/_snapshot/backups/second?wait_for_completion=true";
        let refused = [
            (
                Method::PUT,
                second,
                "cannot create snapshot in a readonly repository",
            ),
            (
                Method::DELETE,
                "/_snapshot/backups/first",
                "cannot delete snapshot from a readonly repository",
            ),
        ];
        for (method, path, why) in refused {
            let (status, answer) = cluster.call(at, method, path, None).await;
            assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{answer}");
            assert_eq!(answer["error"]["reason"], format!("[backups] {why}"));
        }
    }
    let listed = ok(&cluster, 3, Method::GET, "/_snapshot/backups/_all", None).await;
    assert_eq!(listed["snapshots"].as_array().map(Vec::len), Some(1));
}
