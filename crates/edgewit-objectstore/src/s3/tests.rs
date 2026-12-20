use serde_json::{Map, Value, json};

use super::*;

fn repository(settings: &Value) -> Repository {
    let settings: Map<String, Value> = settings.as_object().cloned().unwrap_or_default();
    Repository {
        kind: "s3".to_owned(),
        settings,
    }
}

fn credentials() -> Credentials {
    Credentials {
        access_key: "test-access".to_owned(),
        secret_key: "changeme".to_owned(),
        session_token: None,
    }
}

#[test]
fn the_settings_name_the_bucket_path_and_endpoint() {
    let store = S3Store::open(
        "r",
        &repository(&json!({"bucket": "b", "base_path": "/snapshots/", "endpoint": "http://minio:9000", "path_style_access": "true"})),
        Some(credentials()),
    )
    .unwrap();
    assert_eq!(store.location(), "s3://b/snapshots");
    assert_eq!(
        (store.scheme.as_str(), store.host.as_str()),
        ("http", "minio:9000")
    );
    assert!(store.path_style);
    assert_eq!(
        store.base.name("s1/snapshot.json"),
        "snapshots/s1/snapshot.json"
    );
    assert_eq!(
        store.base.key("snapshots/s1/snapshot.json"),
        Some("s1/snapshot.json")
    );
    assert_eq!(store.base.key("other/s1"), None);
    assert_eq!(store.base.under(""), "snapshots/");

    let aws = S3Store::open(
        "r",
        &repository(&json!({"bucket": "b", "region": "eu-north-1"})),
        Some(credentials()),
    )
    .unwrap();
    assert_eq!(aws.host, "s3.eu-north-1.amazonaws.com");
    assert_eq!(aws.base.under(""), "");
    assert_eq!(aws.base.under("s1"), "s1/");
}

#[test]
fn a_repository_without_bucket_credentials_or_with_a_secret_is_refused() {
    let reason = |settings: Value, credentials: Option<Credentials>| {
        S3Store::open("r", &repository(&settings), credentials)
            .unwrap_err()
            .reason
    };
    assert_eq!(
        reason(json!({}), Some(credentials())),
        "[r] No bucket defined for s3 repository"
    );
    assert!(reason(json!({"bucket": "b"}), None).contains("AWS_ACCESS_KEY_ID"));
    assert!(
        reason(
            json!({"bucket": "b", "secret_key": "changeme"}),
            Some(credentials())
        )
        .contains("[secret_key] is insecure")
    );
    assert!(
        reason(
            json!({"bucket": "b", "endpoint": "ftp://x"}),
            Some(credentials())
        )
        .contains("unsupported protocol")
    );
}
