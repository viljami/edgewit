use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::settings::Update;

const EXPLICIT: &str = "Validation Failed: 1: private index setting [index.remote_store.enabled] can not be set explicitly;";
const DOCUMENTS: &str =
    "To enable index.remote_store.enabled, index.replication.type should be set to SEGMENT";

/// As OpenSearch 3.10.1 refuses them.
#[rstest]
#[case::disabled(json!({"index.remote_store.enabled": false}), EXPLICIT)]
#[case::enabled(json!({"index.remote_store.enabled": true}), DOCUMENTS)]
#[case::enabled_with_segments(
    json!({"index.remote_store.enabled": true, "index.replication.type": "SEGMENT"}),
    EXPLICIT
)]
#[case::segments(
    json!({"index": {"remote_store": {"segment": {"repository": "x"}}}}),
    "Settings index.remote_store.segment.repository can only be set/enabled when index.remote_store.enabled is set to true"
)]
#[case::translog(
    json!({"index.remote_store.translog.repository": "x"}),
    "Settings index.remote_store.translog.repository can only be set/enabled when index.remote_store.enabled is set to true"
)]
fn a_client_cannot_choose_the_repositories(#[case] settings: Value, #[case] reason: &str) {
    assert_eq!(IndexSettings::parse(&settings).unwrap_err().reason, reason);
}

#[test]
fn a_client_cannot_change_them() {
    let refused = Update::from_body(br#"{"index.remote_store.enabled": false}"#).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::SettingsException);
    assert_eq!(
        refused.reason,
        "can not update private setting [index.remote_store.enabled]; this setting is managed by OpenSearch"
    );
}

#[rstest]
#[case::nothing("{}", true)]
#[case::segment(r#"{"settings": {"replication.type": "SEGMENT"}}"#, true)]
#[case::document(
    r#"{"settings": {"index": {"replication": {"type": "DOCUMENT"}}}}"#,
    false
)]
fn document_replication_is_refused(#[case] body: &str, #[case] accepted: bool) {
    assert_eq!(check_replication(body.as_bytes()).is_ok(), accepted);
}
