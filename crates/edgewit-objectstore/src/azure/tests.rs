use serde_json::{Map, Value, json};

use super::*;

fn repository(settings: &Value) -> Repository {
    let settings: Map<String, Value> = settings.as_object().cloned().unwrap_or_default();
    Repository {
        kind: "azure".to_owned(),
        settings,
    }
}

fn credentials() -> Credentials {
    Credentials {
        account: "acct".to_owned(),
        key: "dGVzdC1rZXk=".to_owned(),
    }
}

#[test]
fn the_settings_name_the_container_path_and_endpoint() {
    let azure = AzureStore::open(
        "r",
        &repository(&json!({"base_path": "/snaps/"})),
        Some(credentials()),
    )
    .unwrap();
    assert_eq!(azure.origin, "https://acct.blob.core.windows.net");
    assert_eq!(azure.root, "");
    assert_eq!(azure.location(), "azure://opensearch-snapshots/snaps");
    assert_eq!(
        azure.base.name("s1/snapshot.json"),
        "snaps/s1/snapshot.json"
    );
    assert_eq!(
        azure.base.key("snaps/s1/snapshot.json"),
        Some("s1/snapshot.json")
    );
    assert_eq!(azure.base.under(""), "snaps/");

    let azurite = AzureStore::open(
        "r",
        &repository(
            &json!({"container": "c", "endpoint": "http://127.0.0.1:10000/devstoreaccount1/"}),
        ),
        Some(credentials()),
    )
    .unwrap();
    assert_eq!(
        (azurite.origin.as_str(), azurite.root.as_str()),
        ("http://127.0.0.1:10000", "/devstoreaccount1")
    );
    assert_eq!(azurite.base.under(""), "");
}

#[test]
fn a_repository_without_credentials_or_with_a_secret_is_refused() {
    let reason = |settings: Value, credentials: Option<Credentials>| {
        AzureStore::open("r", &repository(&settings), credentials)
            .unwrap_err()
            .reason
    };
    assert!(reason(json!({}), None).contains("AZURE_STORAGE_KEY"));
    assert!(reason(json!({"key": "changeme"}), Some(credentials())).contains("[key] is insecure"));
    assert!(
        reason(json!({"endpoint": "ftp://x"}), Some(credentials()))
            .contains("not an http or https URL")
    );
}
