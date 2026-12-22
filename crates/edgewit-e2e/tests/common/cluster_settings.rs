//! Cluster settings are shared by every test that runs at the same time: a test that sets one holds this lock.

use serde_json::{Value, json};
use tokio::sync::{Mutex, MutexGuard};

use crate::call::ok;

static CLUSTER_SETTINGS: Mutex<()> = Mutex::const_new(());

/// Keeps every other test from setting cluster settings until the guard is dropped.
pub async fn lock() -> MutexGuard<'static, ()> {
    CLUSTER_SETTINGS.lock().await
}

/// Sets the persistent `setting`; `null` removes it.
pub async fn set(setting: &str, value: &Value) {
    let body = json!({"persistent": {setting: value}}).to_string();
    ok("PUT", "/_cluster/settings", Some(&body)).await;
}
