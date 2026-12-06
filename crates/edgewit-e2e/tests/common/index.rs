//! Index helpers shared by the e2e test binaries.
//!
//! The server under test may be shared (the oracle has its own system indices, the Edgewit container serves every
//! test), so each test creates indices under its own unique name and removes only those, never `_all` or `*`.

use std::{
    process,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use edgewit_e2e::base_url;
use reqwest::Response;
use serde_json::Value;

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

/// `PUT /{name}`, with `body` as JSON when given.
pub async fn put_index(name: &str, body: Option<&Value>) -> Response {
    let request = reqwest::Client::new().put(format!("{}/{name}", base_url()));
    let request = match body {
        Some(body) => request.json(body),
        None => request,
    };
    request.send().await.unwrap()
}

/// `DELETE /{name}`, ignoring the outcome: cleanup must not fail a test, and a server without the route keeps the
/// index until its container goes away.
pub async fn delete_index_quietly(name: &str) {
    let _ = reqwest::Client::new()
        .delete(format!("{}/{name}", base_url()))
        .send()
        .await;
}
