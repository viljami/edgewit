//! `s3` repositories (ADR 0069), against a fake S3 that checks every `SigV4` signature.

mod fake;

use edgewit_objectstore::Remote;
use serde_json::json;

use crate::{node, refused, remote_store, round_trip, searchable};

#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_in_an_s3_bucket_restores() {
    let s3 = fake::start().await;
    let (server, _data) = node(Remote::default().with_s3(fake::credentials())).await;
    let repository = json!({"type": "s3", "settings": {
        "bucket": "backups", "base_path": "edgewit", "endpoint": s3.endpoint, "path_style_access": true,
    }});
    let stored = || s3.objects.lock().unwrap().keys().cloned().collect();
    round_trip(&server, &repository, stored, "backups/edgewit").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_shard_comes_back_from_an_s3_bucket() {
    let s3 = fake::start().await;
    let repository = json!({"type": "s3", "settings": {
        "bucket": "shards", "base_path": "edgewit", "endpoint": s3.endpoint, "path_style_access": "true",
    }});
    let stored = || s3.objects.lock().unwrap().keys().cloned().collect();
    let remote = Remote::default().with_s3(fake::credentials());
    remote_store::round_trip(remote, &repository, stored).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_is_searched_in_an_s3_bucket() {
    let s3 = fake::start().await;
    let repository = json!({"type": "s3", "settings": {
        "bucket": "shards", "base_path": "edgewit", "endpoint": s3.endpoint, "path_style_access": "true",
    }});
    let stored = || s3.objects.lock().unwrap().keys().cloned().collect();
    let remote = Remote::default().with_s3(fake::credentials());
    searchable::round_trip(remote, &repository, stored).await;
}

#[tokio::test]
async fn an_s3_repository_needs_a_bucket_and_keeps_no_secret() {
    let (server, _data) = node(Remote::default().with_s3(fake::credentials())).await;
    assert_eq!(
        refused(&server, &json!({"type": "s3", "settings": {}})).await,
        "[cloud] No bucket defined for s3 repository"
    );
    assert_eq!(
        refused(
            &server,
            &json!({"type": "s3", "settings": {"bucket": "b", "secret_key": "changeme"}})
        )
        .await,
        "[cloud] setting [secret_key] is insecure: credentials are not repository settings, set \
         AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY on every node"
    );
    server
        .get("/_snapshot/cloud")
        .expect_failure()
        .await
        .assert_status_not_found();
}
