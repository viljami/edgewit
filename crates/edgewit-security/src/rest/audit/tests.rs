use rstest::rstest;
use serde_json::json;

use super::{get, patch, put};
use crate::audit::AuditConfig;

#[test]
fn get_shows_the_config_and_no_read_only_field() {
    let reply = get(&AuditConfig::default());
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body["_readonly"], json!([]));
    assert_eq!(reply.body["config"]["enabled"], json!(true));
    assert_eq!(
        reply.body["config"]["audit"]["ignore_users"],
        json!(["kibanaserver"])
    );
    assert_eq!(
        reply.body["config"]["compliance"]["internal_config"],
        json!(true)
    );
}

#[test]
fn put_replaces_the_config() {
    let (config, reply) = put(
        &json!({"enabled": false, "audit": {"disabled_categories": ["NONE"]}, "compliance": {}}),
    )
    .unwrap();
    assert!(!config.enabled);
    assert!(config.audit.disabled_categories.is_empty());
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        json!({"status": "OK", "message": "'config' updated."})
    );
}

#[rstest]
#[case::invalid_key(
    json!({"enabled": true, "sink": "x"}),
    json!({"status": "error", "reason": "Invalid configuration", "invalid_keys": {"keys": "sink"}})
)]
#[case::enabled_not_boolean(
    json!({"enabled": "yes"}),
    json!({"status": "error", "reason": "Wrong datatype", "enabled": "Boolean expected"})
)]
#[case::audit_not_object(
    json!({"audit": []}),
    json!({"status": "error", "reason": "Wrong datatype", "audit": "Object expected"})
)]
#[case::unknown_field(
    json!({"audit": {"log_everything": true}}),
    json!({"status": "error", "reason": "Could not parse content of request."})
)]
#[case::category_not_on_rest(
    json!({"audit": {"disabled_rest_categories": ["INDEX_EVENT"]}}),
    json!({"status": "error", "reason": "Could not parse content of request."})
)]
#[case::compliance_category(
    json!({"audit": {"disabled_categories": ["COMPLIANCE_DOC_READ"]}}),
    json!({"status": "error", "reason": "Could not parse content of request."})
)]
fn put_refuses_what_the_plugin_refuses(
    #[case] body: serde_json::Value,
    #[case] answer: serde_json::Value,
) {
    let refused = put(&body).unwrap_err();
    assert_eq!(refused.status, 400);
    assert_eq!(refused.body, answer);
}

#[test]
fn patch_changes_one_field() {
    let (config, reply) = patch(
        &AuditConfig::default(),
        &json!([{"op": "replace", "path": "/config/audit/ignore_users", "value": ["svc"]},
                {"op": "add", "path": "/config/enabled", "value": false}]),
    )
    .unwrap();
    assert_eq!(config.audit.ignore_users, ["svc"]);
    assert!(!config.enabled);
    assert_eq!(
        reply.body,
        json!({"status": "OK", "message": "Resource updated."})
    );
}

#[test]
fn patch_to_an_invalid_config_is_refused() {
    let refused = patch(
        &AuditConfig::default(),
        &json!([{"op": "add", "path": "/config/audit/disabled_categories", "value": ["LOGIN"]}]),
    )
    .unwrap_err();
    assert_eq!(refused.status, 400);
}
