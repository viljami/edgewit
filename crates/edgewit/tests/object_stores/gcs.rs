//! `gcs` repositories (ADR 0071), against a fake Cloud Storage whose token URI checks each service account JWT.

mod fake;

use edgewit_objectstore::{Remote, gcs::Credentials};
use serde_json::json;

use crate::{node, refused, remote_store, round_trip, searchable};

#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_in_a_gcs_bucket_restores() {
    let gcs = fake::start().await;
    let credentials = Credentials::from_json(gcs.key_file.as_bytes()).unwrap();
    let (server, _data) = node(Remote::default().with_gcs(credentials)).await;
    let repository = json!({"type": "gcs", "settings": {
        "bucket": "backups", "base_path": "edgewit", "endpoint": gcs.endpoint,
    }});
    let stored = || {
        gcs.service
            .lock()
            .unwrap()
            .objects
            .keys()
            .cloned()
            .collect()
    };
    round_trip(&server, &repository, stored, "backups/edgewit").await;
    assert_eq!(
        gcs.service.lock().unwrap().tokens,
        ["test-token-1"],
        "one token serves every request until it expires"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_shard_comes_back_from_a_gcs_bucket() {
    let gcs = fake::start().await;
    let credentials = Credentials::from_json(gcs.key_file.as_bytes()).unwrap();
    let repository = json!({"type": "gcs", "settings": {
        "bucket": "shards", "base_path": "edgewit", "endpoint": gcs.endpoint,
    }});
    let stored = || {
        let service = gcs.service.lock().unwrap();
        service.objects.keys().cloned().collect()
    };
    let remote = Remote::default().with_gcs(credentials);
    remote_store::round_trip(remote, &repository, stored).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_is_searched_in_a_gcs_bucket() {
    let gcs = fake::start().await;
    let credentials = Credentials::from_json(gcs.key_file.as_bytes()).unwrap();
    let repository = json!({"type": "gcs", "settings": {
        "bucket": "shards", "base_path": "edgewit", "endpoint": gcs.endpoint,
    }});
    let stored = || {
        let service = gcs.service.lock().unwrap();
        service.objects.keys().cloned().collect()
    };
    let remote = Remote::default().with_gcs(credentials);
    searchable::round_trip(remote, &repository, stored).await;
}

#[tokio::test]
async fn a_gcs_repository_needs_a_bucket_and_keeps_no_secret() {
    let (server, _data) = node(Remote::default()).await;
    assert_eq!(
        refused(&server, &json!({"type": "gcs", "settings": {}})).await,
        "[cloud] Setting [bucket] is empty for repository"
    );
    assert_eq!(
        refused(
            &server,
            &json!({"type": "gcs", "settings": {"bucket": "b"}})
        )
        .await,
        "[cloud] no credentials for gcs: set GOOGLE_APPLICATION_CREDENTIALS to a service account key file on every \
         node"
    );
    assert_eq!(
        refused(
            &server,
            &json!({"type": "gcs", "settings": {"bucket": "b", "credentials_file": "changeme"}})
        )
        .await,
        "[cloud] setting [credentials_file] is insecure: credentials are not repository settings, set \
         GOOGLE_APPLICATION_CREDENTIALS on every node"
    );
}
