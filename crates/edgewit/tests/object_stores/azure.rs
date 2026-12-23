//! `azure` repositories (ADR 0070), against a fake Blob service that checks every Shared Key signature.

mod fake;

use edgewit_objectstore::Remote;
use serde_json::json;

use crate::{node, refused, remote_store, round_trip, searchable};

#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_in_an_azure_container_restores() {
    let azure = fake::start().await;
    let (server, _data) = node(Remote::default().with_azure(fake::credentials())).await;
    let repository = json!({"type": "azure", "settings": {
        "container": "backups", "base_path": "edgewit", "endpoint": azure.endpoint,
    }});
    let stored = || azure.blobs.lock().unwrap().keys().cloned().collect();
    round_trip(&server, &repository, stored, "backups/edgewit").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_shard_comes_back_from_an_azure_container() {
    let azure = fake::start().await;
    let repository = json!({"type": "azure", "settings": {
        "container": "shards", "base_path": "edgewit", "endpoint": azure.endpoint,
    }});
    let stored = || azure.blobs.lock().unwrap().keys().cloned().collect();
    let remote = Remote::default().with_azure(fake::credentials());
    remote_store::round_trip(remote, &repository, stored).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_is_searched_in_an_azure_container() {
    let azure = fake::start().await;
    let repository = json!({"type": "azure", "settings": {
        "container": "shards", "base_path": "edgewit", "endpoint": azure.endpoint,
    }});
    let stored = || azure.blobs.lock().unwrap().keys().cloned().collect();
    let remote = Remote::default().with_azure(fake::credentials());
    searchable::round_trip(remote, &repository, stored).await;
}

#[tokio::test]
async fn an_azure_repository_keeps_no_secret() {
    let (server, _data) = node(Remote::default().with_azure(fake::credentials())).await;
    assert_eq!(
        refused(
            &server,
            &json!({"type": "azure", "settings": {"key": "changeme"}})
        )
        .await,
        "[cloud] setting [key] is insecure: credentials are not repository settings, set AZURE_STORAGE_ACCOUNT \
         and AZURE_STORAGE_KEY on every node"
    );
}
