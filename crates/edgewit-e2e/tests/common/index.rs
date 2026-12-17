//! Index helpers shared by the e2e test binaries.
//!
//! The server under test may be shared (the oracle has its own system indices, the Edgewit container serves every
//! test), so each test creates indices under its own unique name and removes only those, never `_all` or `*`.
//!
//! On OpenSearch every new index turns the cluster yellow until its primary starts, and an index that asks for replicas
//! keeps it yellow until it is deleted. So a test that asserts the cluster's health takes [`quiet_cluster`] and never
//! runs while [`put_index`] is creating an index, [`delete_index_quietly`] is deleting one or a test holding
//! [`changing_cluster`] is changing one.

use std::{
    process,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use edgewit_e2e::base_url;
use reqwest::{Response, StatusCode};
use serde_json::Value;
use tokio::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::response::get;

/// Index creations share it; a health assertion holds it alone.
static CLUSTER: RwLock<()> = RwLock::const_new(());

/// Waits until no test is creating an index and keeps others from starting one until the guard is dropped.
pub async fn quiet_cluster() -> RwLockWriteGuard<'static, ()> {
    CLUSTER.write().await
}

/// Held while a test changes what the cluster's health depends on (an index's replicas, say), so no
/// [`quiet_cluster`] holder sees the change halfway. Never hold it across [`put_index`] or [`delete_index_quietly`]:
/// they take it themselves, and a waiting [`quiet_cluster`] would deadlock the second read.
pub async fn changing_cluster() -> RwLockReadGuard<'static, ()> {
    CLUSTER.read().await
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

/// `PUT /{name}`, with `body` as JSON when given. Returns once the new index's primaries have started (or after
/// 10 s), so a [`quiet_cluster`] holder never sees them initializing. A one-node cluster stays yellow while an index
/// asks for replicas, so it waits for yellow, not green.
pub async fn put_index(name: &str, body: Option<&Value>) -> Response {
    let _creating = changing_cluster().await;
    let client = reqwest::Client::new();
    let request = client.put(format!("{}/{name}", base_url()));
    let request = match body {
        Some(body) => request.json(body),
        None => request,
    };
    let response = request.send().await.unwrap();
    let _ = client
        .get(format!(
            "{}/_cluster/health?wait_for_status=yellow&wait_for_no_initializing_shards=true&timeout=10s",
            base_url()
        ))
        .send()
        .await;
    response
}

/// `DELETE /{name}`, ignoring the outcome: cleanup must not fail a test, and a server without the route keeps the
/// index until its container goes away. Deleting an index that asks for replicas turns the cluster green, so it
/// waits for [`quiet_cluster`] holders like [`put_index`] does.
pub async fn delete_index_quietly(name: &str) {
    let _deleting = changing_cluster().await;
    let _ = reqwest::Client::new()
        .delete(format!("{}/{name}", base_url()))
        .send()
        .await;
}

/// The value of `name` in the `GET /{name}` body, after checking that the body holds that one index only.
pub async fn get_index(name: &str) -> Value {
    let response = get(&format!("/{name}")).await;
    let status = response.status();
    let body: Value = response.json().await.unwrap();
    assert_eq!(status, StatusCode::OK, "GET /{name} -> {body}");
    let indices = body
        .as_object()
        .unwrap_or_else(|| panic!("GET body is not an object: {body}"));
    assert_eq!(
        indices.keys().collect::<Vec<_>>(),
        [name],
        "indices in {body}"
    );
    body[name].clone()
}

/// The string at `pointer` under `settings.index` of a `GET /{index}` value.
pub fn index_setting<'a>(index: &'a Value, pointer: &str) -> &'a str {
    index
        .pointer(&format!("/settings/index{pointer}"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("settings.index{pointer} is not a string in {index}"))
}

/// Asserts the settings every new index `name` gets from the server, whatever its body: provided name, a creation
/// date within 60 s of now, a 22-character URL-safe uuid, a numeric `version.created` and document replication.
pub fn assert_fresh_index_identity(index: &Value, name: &str) {
    assert_eq!(index_setting(index, "/provided_name"), name);
    assert_eq!(index_setting(index, "/replication/type"), "DOCUMENT");
    let uuid = index_setting(index, "/uuid");
    assert!(is_url_safe_base64_uuid(uuid), "uuid {uuid:?}");
    let version = index_setting(index, "/version/created");
    assert!(is_digits(version), "version.created {version:?}");
    let creation_date = index_setting(index, "/creation_date");
    assert!(is_digits(creation_date), "creation_date {creation_date:?}");
    let created: u64 = creation_date.parse().unwrap();
    assert!(
        now_millis().abs_diff(created) <= 60_000,
        "creation_date {created} is not within 60 s of now"
    );
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn now_millis() -> u64 {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis();
    u64::try_from(millis).unwrap()
}

fn is_url_safe_base64_uuid(uuid: &str) -> bool {
    uuid.len() == 22
        && uuid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
