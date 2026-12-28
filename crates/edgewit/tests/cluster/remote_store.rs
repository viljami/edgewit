//! Remote-backed indices in a cluster (ADR 0142): a shard whose only node is lost for good comes back on another node
//! with every acknowledged write.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use http::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use super::{Cluster, LOGS, REPLICATED};

/// What every node gets to keep its indices in two repositories under `dir`.
pub(super) fn storage(dir: &Path) -> Vec<(String, String)> {
    let repo = dir.join("repo");
    let mut env = vec![("path.repo".to_owned(), repo.display().to_string())];
    let mut set = |name: &str, value: &str| {
        env.push((format!("node.attr.remote_store.{name}"), value.to_owned()));
    };
    for (what, repository) in [("segment", "segs"), ("translog", "logs"), ("state", "segs")] {
        set(&format!("{what}.repository"), repository);
        set(&format!("repository.{repository}.type"), "fs");
        let location = repo.join(repository).display().to_string();
        set(
            &format!("repository.{repository}.settings.location"),
            &location,
        );
    }
    env
}

/// [`storage`], a key each node encrypts its disk with (ADR 0160) and one for the repositories (ADR 0167).
fn encrypted_storage(dir: &Path) -> Vec<(String, String)> {
    let mut env = storage(dir);
    let (setting, key) = super::encryption::key_file(dir);
    let shared = "EDGEWIT_ENCRYPTION__REPOSITORY_KEY_FILE".to_owned();
    env.push((shared, key.clone()));
    env.push((setting, key));
    env
}

/// Asks node `at` to bring `logs` back, with `params`.
async fn restore(cluster: &Cluster, at: usize, params: &str) -> (StatusCode, Value) {
    let path = format!("/_remotestore/_restore{params}");
    let body = Some(r#"{"indices":["logs"]}"#);
    cluster.call(at, Method::POST, &path, body).await
}

/// The node name and recovery type of the primary of each shard of `logs`, by shard.
async fn primaries(cluster: &Cluster, at: usize) -> Vec<(String, String)> {
    let recovery = cluster.get(at, "/logs/_recovery").await;
    let shards = recovery["logs"]["shards"].as_array().expect("shards");
    let text = |value: &Value| value.as_str().expect("a string").to_owned();
    shards
        .iter()
        .filter(|copy| copy["primary"] == true)
        .map(|copy| (text(&copy["target"]["name"]), text(&copy["type"])))
        .collect()
}

#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_nodes_shards_come_back_with_every_write(
    #[values(storage, encrypted_storage)] env: fn(&Path) -> Vec<(String, String)>,
) {
    let mut cluster = Cluster::start_with(env).await;
    let at = cluster.logs(LOGS).await;
    // After the refresh, and so in the uploaded log alone.
    for n in 10..15 {
        let body = json!({"n": n}).to_string();
        let path = format!("/logs/_doc/{n}");
        let (status, written) = cluster.call(at, Method::PUT, &path, Some(&body)).await;
        assert_eq!(status, StatusCode::CREATED, "{written}");
    }
    let before = primaries(&cluster, at).await;
    let lost = cluster.follower().await;
    let name = cluster.nodes[lost].name.clone();
    cluster.stop(lost).await;
    cluster
        .wait(at, "/_cluster/health", |health| health["status"] == "red")
        .await;

    let (status, answer) = restore(&cluster, at, "").await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer,
        json!({"remote_store": {
            "snapshot": "remote_store",
            "indices": ["logs"],
            "shards": {"total": 3, "failed": 0, "successful": 3},
        }})
    );
    let green = "/_cluster/health?wait_for_status=green&timeout=30s";
    assert_eq!(cluster.get(at, green).await["status"], "green");
    cluster.get(at, "/logs/_refresh").await;
    let sum = r#"{"size":0,"aggs":{"sum":{"sum":{"field":"n"}}}}"#;
    let (_, found) = cluster
        .call(at, Method::POST, "/logs/_search", Some(sum))
        .await;
    assert_eq!(found["_shards"]["failed"], 0, "{found}");
    assert_eq!(found["hits"]["total"]["value"], 15, "{found}");
    assert_eq!(found["aggregations"]["sum"]["value"], 105.0, "{found}");

    for ((was, _), (is, kind)) in before.iter().zip(primaries(&cluster, at).await) {
        assert_ne!(is, name);
        if *was == name {
            assert_eq!(kind, "REMOTE_STORE");
        } else {
            assert_eq!((was, kind.as_str()), (&is, "EMPTY_STORE"));
        }
    }
    let uploads = cluster.get(at, "/_remotestore/stats/logs").await;
    assert_eq!(
        uploads["_shards"],
        json!({"total": 3, "successful": 3, "failed": 0})
    );
    let shards = uploads["indices"]["logs"]["shards"].as_object().unwrap();
    let downloads = shards
        .values()
        .filter(|shard| shard[0]["translog"]["download"]["total_downloads"]["succeeded"] == 1);
    let moved = before.iter().filter(|(was, _)| *was == name).count();
    assert_eq!(downloads.count(), moved, "{uploads}");

    if std::ptr::fn_addr_eq(env, encrypted_storage as fn(&Path) -> _) {
        let repo = cluster.dir.path().join("repo");
        let markers = ["_encryption.json"; 2];
        assert_eq!(super::encryption::plain(&repo), markers);
    }

    // The node comes back with shards that others hold now.
    cluster.restart(lost);
    cluster.wait_for_nodes(at, 4).await;
    cluster.get(at, green).await;
    let counted = cluster.get(at, "/logs/_count").await;
    assert_eq!(counted["count"], 15, "{counted}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_index_is_restored_and_opens() {
    let cluster = Cluster::start_with(storage).await;
    let at = cluster.logs(REPLICATED).await;
    let all = "?restore_all_shards=true";
    let (status, refused) = restore(&cluster, at, all).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{refused}");
    assert_eq!(
        refused["error"]["reason"],
        "cannot restore index [logs] because an open index with same name/uuid already exists in the cluster. Close \
         the existing index."
    );
    let (status, closed) = cluster.call(at, Method::POST, "/logs/_close", None).await;
    assert_eq!(status, StatusCode::OK, "{closed}");
    let (status, answer) = restore(&cluster, at, all).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let green = "/_cluster/health/logs?wait_for_status=green&timeout=30s";
    assert_eq!(cluster.get(at, green).await["status"], "green");
    for preference in ["_primary", "_replica"] {
        let path = format!("/logs/_count?preference={preference}");
        assert_eq!(cluster.get(at, &path).await["count"], 10);
    }
    for (_, kind) in primaries(&cluster, at).await {
        assert_eq!(kind, "REMOTE_STORE");
    }
}

/// How many files in the directories of index `uuid` are under `dir`.
fn files_of(uuid: &str, dir: &Path) -> usize {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let counts = entries.map(|entry| {
        let path = entry.path();
        if path.is_dir() {
            return files_of(uuid, &path);
        }
        usize::from(path.to_string_lossy().contains(uuid))
    });
    counts.sum()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_index_leaves_the_repositories_and_the_others_stay() {
    let cluster = Cluster::start_with(storage).await;
    let at = cluster.logs(LOGS).await;
    let (status, made) = cluster.call(at, Method::PUT, "/kept", Some(LOGS)).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let settings = cluster.get(at, "/logs,kept/_settings").await;
    let uuid = |name: &str| {
        let uuid = settings[name]["settings"]["index"]["uuid"].as_str();
        uuid.expect("a uuid").to_owned()
    };
    let (gone, kept) = (uuid("logs"), uuid("kept"));
    let repo = cluster.dir.path().join("repo");
    let started = Instant::now();
    while files_of(&gone, &repo) == 0 || files_of(&kept, &repo) == 0 {
        assert!(started.elapsed() < super::SETTLE, "nothing was uploaded");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let (status, deleted) = cluster.call(at, Method::DELETE, "/logs", None).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");

    let started = Instant::now();
    while files_of(&gone, &repo) > 0 {
        assert!(started.elapsed() < super::SETTLE, "the index stayed");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(files_of(&kept, &repo) > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_that_keeps_its_indices_elsewhere_may_not_join() {
    let mut cluster = Cluster::start_with(storage).await;
    let env = std::mem::take(&mut cluster.env);
    let other = cluster.add_data_node("n4");
    cluster.env = env;
    let log = cluster.dir.path().join(cluster.manager(0).await + ".log");
    let refused = "a non remote store node [n4] is trying to join a remote store cluster";
    let started = Instant::now();
    while !std::fs::read_to_string(&log).unwrap().contains(refused) {
        assert!(started.elapsed() < super::SETTLE, "n4 was not refused");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    cluster.wait_for_nodes(0, 4).await;
    cluster.stop(other).await;
}
