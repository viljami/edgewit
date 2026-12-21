//! Compliance audit logging of configuration changes (ADR 0076): `COMPLIANCE_INTERNAL_CONFIG_WRITE` for changes to the
//! security and audit configuration, and `CLUSTER_SETTINGS_CHANGED` and `INDEX_SETTINGS_CHANGED` for settings updates.

use rstest::rstest;
use serde_json::{Value, json};

use super::{
    NEW_PASSWORD,
    audit::{audited, events},
    compliance::{compliance, field, of, send},
    indices,
};

/// `audit.yml` recording every category, so the settings events are too.
const ALL_CATEGORIES: &str = "  audit:\n    disabled_categories: [NONE]\n";

#[tokio::test]
async fn security_changes_are_recorded_without_their_body_by_default() {
    let (fixture, mut receive) = audited(None);
    let server = &fixture.server;
    send(
        server,
        "admin",
        "PUT",
        "/_plugins/_security/api/roles/auditors",
        Some(json!({"cluster_permissions": ["cluster_monitor"]})),
    )
    .await;

    let writes = of(&events(&mut receive), "COMPLIANCE_INTERNAL_CONFIG_WRITE");
    assert_eq!(field(&writes, "audit_trace_doc_id"), ["roles"]);
    let event = &writes[0];
    assert_eq!(
        event["audit_trace_indices"],
        json!([".opendistro_security"])
    );
    assert_eq!(event["audit_request_effective_user"], "admin");
    assert_eq!(event["audit_request_layer"], Value::Null);
    assert_eq!(event["audit_request_body"], Value::Null);
    assert_eq!(event["audit_compliance_diff_content"], Value::Null);
}

#[tokio::test]
async fn a_new_user_shows_its_configuration_with_the_hashes_hidden() {
    let (fixture, mut receive) = audited(Some(&compliance(&["internal_config: true"])));
    let server = &fixture.server;
    send(
        server,
        "admin",
        "PUT",
        "/_plugins/_security/api/internalusers/auditor",
        Some(json!({"password": NEW_PASSWORD})),
    )
    .await;

    let writes = of(&events(&mut receive), "COMPLIANCE_INTERNAL_CONFIG_WRITE");
    assert_eq!(field(&writes, "audit_trace_doc_id"), ["internalusers"]);
    let body: Value = serde_json::from_str(writes[0]["audit_request_body"].as_str().expect("body"))
        .expect("json body");
    assert_eq!(
        body["_meta"],
        json!({"type": "internalusers", "config_version": 2})
    );
    assert_eq!(body["auditor"]["hash"], "__HASH__");
    assert_eq!(body["admin"]["hash"], "__HASH__");
}

#[tokio::test]
async fn an_audit_configuration_change_is_recorded() {
    let (fixture, mut receive) = audited(None);
    let server = &fixture.server;
    send(
        server,
        "admin",
        "PATCH",
        "/_plugins/_security/api/audit",
        Some(json!([{"op": "replace", "path": "/config/audit/log_request_body", "value": false}])),
    )
    .await;

    let writes = of(&events(&mut receive), "COMPLIANCE_INTERNAL_CONFIG_WRITE");
    assert_eq!(field(&writes, "audit_trace_doc_id"), ["audit"]);
}

#[tokio::test]
async fn ignored_users_change_the_security_configuration_unrecorded() {
    let lines = ["internal_config: true", "write_ignore_users: [admin]"];
    let (fixture, mut receive) = audited(Some(&compliance(&lines)));
    send(
        &fixture.server,
        "admin",
        "PUT",
        "/_plugins/_security/api/roles/auditors",
        Some(json!({"cluster_permissions": ["cluster_monitor"]})),
    )
    .await;

    assert!(of(&events(&mut receive), "COMPLIANCE_INTERNAL_CONFIG_WRITE").is_empty());
}

#[tokio::test]
async fn cluster_settings_changes_show_their_old_and_new_values() {
    let (fixture, mut receive) = audited(Some(ALL_CATEGORIES));
    let server = &fixture.server;
    let setting = "cluster.routing.allocation.enable";
    send(
        server,
        "admin",
        "PUT",
        "/_cluster/settings",
        Some(json!({"persistent": {setting: "primaries"}})),
    )
    .await;
    send(
        server,
        "admin",
        "PUT",
        "/_cluster/settings",
        Some(json!({"persistent": {setting: null}})),
    )
    .await;

    let changes = of(&events(&mut receive), "CLUSTER_SETTINGS_CHANGED");
    assert_eq!(
        field(&changes, "audit_request_layer"),
        ["TRANSPORT", "TRANSPORT"]
    );
    assert_eq!(
        changes[0]["audit_transport_action"],
        "cluster:admin/settings/update"
    );
    assert_eq!(
        changes[0]["audit_transport_request_type"],
        "ClusterUpdateSettingsRequest"
    );
    assert_eq!(changes[0]["audit_request_effective_user"], "admin");
    assert_eq!(
        field(&changes, "audit_settings_changes"),
        [
            &json!([{"setting": setting, "old_value": null, "new_value": "primaries", "scope": "persistent", "operation": "set"}]),
            &json!([{"setting": setting, "old_value": "primaries", "new_value": null, "scope": "persistent", "operation": "removed"}]),
        ]
    );
}

#[tokio::test]
async fn index_settings_changes_name_their_index() {
    let (fixture, mut receive) = audited(Some(ALL_CATEGORIES));
    let server = &fixture.server;
    indices(server).await;
    send(
        server,
        "admin",
        "PUT",
        "/logs-a/_settings",
        Some(json!({"index": {"number_of_replicas": 2}})),
    )
    .await;

    let changes = of(&events(&mut receive), "INDEX_SETTINGS_CHANGED");
    assert_eq!(changes.len(), 1);
    let event = &changes[0];
    assert_eq!(
        event["audit_transport_action"],
        "indices:admin/settings/update"
    );
    assert_eq!(
        event["audit_transport_request_type"],
        "UpdateSettingsRequest"
    );
    assert_eq!(event["audit_trace_indices"], json!(["logs-a"]));
    assert_eq!(event["audit_trace_resolved_indices"], json!(["logs-a"]));
    assert_eq!(
        event["audit_settings_changes"],
        json!([{"setting": "index.number_of_replicas", "old_value": "1", "new_value": "2", "scope": "index", "operation": "set"}])
    );
}

#[rstest]
#[case::cluster("/_cluster/settings", json!({"persistent": {"cluster.routing.allocation.enable": "primaries"}}))]
#[case::index("/logs-a/_settings", json!({"index": {"number_of_replicas": 2}}))]
#[tokio::test]
async fn settings_changes_are_not_recorded_by_default(#[case] path: &str, #[case] body: Value) {
    let (fixture, mut receive) = audited(None);
    let server = &fixture.server;
    indices(server).await;
    send(server, "admin", "PUT", path, Some(body)).await;

    let recorded = events(&mut receive);
    assert!(of(&recorded, "CLUSTER_SETTINGS_CHANGED").is_empty());
    assert!(of(&recorded, "INDEX_SETTINGS_CHANGED").is_empty());
}
