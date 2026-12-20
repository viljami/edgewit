use serde_json::{Map, json};

use super::*;

fn repository(settings: &Value) -> Repository {
    let settings: Map<String, Value> = settings.as_object().cloned().unwrap_or_default();
    Repository {
        kind: "gcs".to_owned(),
        settings,
    }
}

fn reason(settings: &Value) -> String {
    GcsStore::open("r", &repository(settings), None)
        .unwrap_err()
        .reason
}

#[test]
fn a_repository_needs_a_bucket_and_credentials_and_keeps_no_secret() {
    assert_eq!(
        reason(&json!({})),
        "[r] Setting [bucket] is empty for repository"
    );
    assert_eq!(
        reason(&json!({"bucket": "b"})),
        "[r] no credentials for gcs: set GOOGLE_APPLICATION_CREDENTIALS to a service account key file on every node"
    );
    assert_eq!(
        reason(&json!({"bucket": "b", "credentials_file": "changeme"})),
        "[r] setting [credentials_file] is insecure: credentials are not repository settings, set \
         GOOGLE_APPLICATION_CREDENTIALS on every node"
    );
}

#[test]
fn an_object_size_is_a_string_or_a_number() {
    assert_eq!(size(&json!({"size": "12"})), 12);
    assert_eq!(size(&json!({"size": 7})), 7);
    assert_eq!(size(&json!({})), 0);
}
