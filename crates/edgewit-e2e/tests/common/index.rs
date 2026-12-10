//! Index helpers shared by the e2e test binaries.
//!
//! The server under test may be shared (the oracle has its own system indices, the Edgewit container serves every
//! test), so each test creates indices under its own unique name and removes only those, never `_all` or `*`.
//!
//! On OpenSearch every new index turns the cluster yellow until its primary starts, so a test that asserts the
//! cluster's health takes [`quiet_cluster`] and never runs while [`put_index`] is creating one.

use std::{
    process,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use edgewit_e2e::base_url;
use reqwest::Response;
use serde_json::Value;
use tokio::sync::{RwLock, RwLockWriteGuard};

/// Index creations share it; a health assertion holds it alone.
static CLUSTER: RwLock<()> = RwLock::const_new(());

/// Waits until no test is creating an index and keeps others from starting one until the guard is dropped.
pub async fn quiet_cluster() -> RwLockWriteGuard<'static, ()> {
    CLUSTER.write().await
}

/// A lowercase index name starting with `prefix` that no other test, run or process uses.
pub fn unique_name(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{}-{nanos}-{n}", process::id())
}

/// `PUT /{name}`, with `body` as JSON when given. Returns once the cluster is green again (or after 10 s), so a
/// [`quiet_cluster`] holder never sees the new index's start-up yellow.
pub async fn put_index(name: &str, body: Option<&Value>) -> Response {
    let _creating = CLUSTER.read().await;
    let client = reqwest::Client::new();
    let request = client.put(format!("{}/{name}", base_url()));
    let request = match body {
        Some(body) => request.json(body),
        None => request,
    };
    let response = request.send().await.unwrap();
    let _ = client
        .get(format!(
            "{}/_cluster/health?wait_for_status=green&timeout=10s",
            base_url()
        ))
        .send()
        .await;
    response
}

/// `DELETE /{name}`, ignoring the outcome: cleanup must not fail a test, and a server without the route keeps the
/// index until its container goes away.
pub async fn delete_index_quietly(name: &str) {
    let _ = reqwest::Client::new()
        .delete(format!("{}/{name}", base_url()))
        .send()
        .await;
}
