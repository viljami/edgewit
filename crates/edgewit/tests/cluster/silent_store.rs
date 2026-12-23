//! An index policy (ADR 0073) that takes a snapshot into an object store that takes connections and never answers: only
//! the policy waits for it.

use std::{net::TcpListener, time::Duration};

use http::Method;
use serde_json::{Value, json};

use super::Cluster;

async fn put(cluster: &Cluster, path: &str, body: &Value) {
    let at = cluster.node("c1");
    let body = body.to_string();
    let (status, answer) = cluster.call(at, Method::PUT, path, Some(&body)).await;
    assert!(status.is_success(), "{path}: {status} {answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policys_snapshot_holds_up_no_other_change() {
    let cluster = Cluster::start_with(|_| {
        [
            ("EDGEWIT_ISM__JOB_INTERVAL_SECS", "1"),
            ("AWS_ACCESS_KEY_ID", "test"),
            ("AWS_SECRET_ACCESS_KEY", "changeme"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .to_vec()
    })
    .await;
    let silent = TcpListener::bind("127.0.0.1:0").expect("bind");
    let endpoint = format!("http://{}", silent.local_addr().expect("an address"));
    let settings = json!({"bucket": "b", "endpoint": endpoint, "path_style_access": true});
    let repository = json!({"type": "s3", "settings": settings});
    put(&cluster, "/_snapshot/silent", &repository).await;
    let snapshot = json!({"snapshot": {"repository": "silent", "snapshot": "s"}});
    let policy = json!({"policy": {
        "description": "back up", "default_state": "kept",
        "states": [{"name": "kept", "actions": [snapshot], "transitions": []}],
        "ism_template": [{"index_patterns": ["logs"], "priority": 1}],
    }});
    put(&cluster, "/_plugins/_ism/policies/backup", &policy).await;
    put(&cluster, "/logs", &json!({})).await;

    silent.set_nonblocking(true).expect("nonblocking");
    let asked = async {
        loop {
            match silent.accept() {
                Ok(connection) => break connection,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
    };
    let _open = tokio::time::timeout(Duration::from_secs(30), asked)
        .await
        .expect("the policy takes its snapshot");

    let index = json!({});
    let created = put(&cluster, "/other", &index);
    let created = tokio::time::timeout(Duration::from_secs(20), created).await;
    assert!(created.is_ok(), "another index waited for the store");
}
