use std::collections::BTreeSet;

use rstest::rstest;
use serde_json::json;

use super::{AuditConfig, DEFAULT_DISABLED, from_value, parse};
use crate::audit::Category;

fn set(categories: &[Category]) -> BTreeSet<Category> {
    categories.iter().copied().collect()
}

#[test]
fn shipped_file_is_the_default() {
    let config = AuditConfig::default();
    assert!(config.enabled);
    assert_eq!(
        config.audit.disabled_categories,
        set(&[
            Category::Authenticated,
            Category::GrantedPrivileges,
            Category::ClusterSettingsChanged,
            Category::IndexSettingsChanged,
        ])
    );
    assert_eq!(config.audit.ignore_users, ["kibanaserver"]);
    assert!(config.compliance.enabled);
    assert!(config.compliance.internal_config);
    assert!(config.compliance.read.read_metadata_only);
    assert!(config.compliance.write.write_metadata_only);
}

#[test]
fn empty_config_takes_the_plugins_defaults() {
    let config = from_value(json!({})).unwrap();
    assert_eq!(config.audit.disabled_categories, set(&DEFAULT_DISABLED));
    assert!(config.audit.disabled_rest_categories.is_empty());
    assert!(config.audit.disabled_transport_categories.is_empty());
    assert!(config.audit.layers.enable_rest && config.audit.layers.enable_transport);
    assert!(config.audit.detail.log_request_body && config.audit.detail.resolve_indices);
    assert!(!config.audit.detail.resolve_bulk_requests);
    assert!(config.audit.exclude_sensitive_headers);
    assert!(!config.compliance.internal_config);
    assert_eq!(config.compliance.read.read_ignore_users, ["kibanaserver"]);
}

#[test]
fn only_legacy_lists_keep_the_old_per_layer_defaults() {
    let config =
        from_value(json!({"audit": {"disabled_rest_categories": ["FAILED_LOGIN"]}})).unwrap();
    assert!(config.audit.disabled_categories.is_empty());
    assert_eq!(
        config.audit.disabled_rest_categories,
        set(&[Category::FailedLogin])
    );
    assert_eq!(
        config.audit.disabled_transport_categories,
        set(&DEFAULT_DISABLED)
    );
}

#[test]
fn unified_and_legacy_lists_work_together() {
    let config = from_value(json!({"audit": {
        "disabled_categories": ["AUTHENTICATED"],
        "disabled_rest_categories": ["SSL_EXCEPTION"]
    }}))
    .unwrap();
    assert_eq!(
        config.audit.disabled_categories,
        set(&[Category::Authenticated])
    );
    assert_eq!(
        config.audit.disabled_rest_categories,
        set(&[Category::SslException])
    );
    assert!(config.audit.disabled_transport_categories.is_empty());
}

#[rstest]
#[case::categories(json!({"audit": {"disabled_categories": ["NONE"]}}))]
#[case::lower_case(json!({"audit": {"disabled_categories": ["none"]}}))]
fn none_disables_nothing(#[case] body: serde_json::Value) {
    assert!(
        from_value(body)
            .unwrap()
            .audit
            .disabled_categories
            .is_empty()
    );
}

#[test]
fn none_ignores_no_user() {
    let config = from_value(json!({"audit": {"ignore_users": ["NONE"]}})).unwrap();
    assert!(config.audit.ignore_users.is_empty());
}

#[rstest]
#[case::unknown_category(json!({"audit": {"disabled_categories": ["LOGIN"]}}), "unknown audit category [LOGIN]")]
#[case::unknown_filter_field(json!({"audit": {"log_everything": true}}), "unknown field `log_everything`")]
#[case::unknown_compliance_field(json!({"compliance": {"watch": true}}), "unknown field `watch`")]
#[case::unknown_top_field(json!({"sink": "x"}), "unknown field `sink`")]
fn invalid_config_is_refused(#[case] body: serde_json::Value, #[case] reason: &str) {
    let err = from_value(body).unwrap_err();
    assert!(err.contains(reason), "{err}");
}

#[test]
fn file_needs_its_meta() {
    let err = parse("config:\n  enabled: false\n").unwrap_err();
    assert_eq!(
        err.0,
        "audit.yml has no _meta: start it with _meta: {type: \"audit\", config_version: 2}"
    );
}

#[test]
fn file_is_read() {
    let config = parse(
        "_meta:\n  type: audit\n  config_version: 2\nconfig:\n  enabled: false\n  audit:\n    enable_transport: false\n",
    )
    .unwrap();
    assert!(!config.enabled);
    assert!(!config.audit.layers.enable_transport);
}

#[test]
fn config_round_trips_through_json() {
    let config = from_value(json!({"audit": {"disabled_rest_categories": ["FAILED_LOGIN"], "ignore_headers": ["/(?i)cookie/"]}})).unwrap();
    let json = serde_json::to_value(&config).unwrap();
    assert_eq!(json["audit"]["ignore_headers"], json!(["/(?i)cookie/"]));
    assert_eq!(json["audit"]["enable_rest"], json!(true));
    assert_eq!(from_value(json).unwrap(), config);
}
