//! `COMPLIANCE_EXTERNAL_CONFIG` (ADR 0076): once per process, at the start or when a change turns it on.

use edgewit_security::audit::{AuditConfig, Node};
use rstest::rstest;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::audit::{categories, events};
use crate::security::audit::Auditor;

/// An audit configuration with `enabled`, `compliance.enabled` and `compliance.external_config`.
fn config(enabled: bool, compliance: bool, external: bool) -> AuditConfig {
    serde_json::from_value(json!({
        "enabled": enabled,
        "compliance": {"enabled": compliance, "external_config": external},
    }))
    .expect("an audit configuration")
}

fn body() -> Value {
    json!({"external_configuration": {"opensearch_yml": {"cluster": {"name": "edgewit"}}}})
}

#[test]
fn the_configuration_of_the_node_is_recorded_once() {
    let (send, mut receive) = mpsc::channel(10);

    let auditor = Auditor::new(config(true, true, true), Node::default(), Some(send))
        .with_external_config(body());
    auditor.replace(config(true, true, true));

    let events = events(&mut receive);
    assert_eq!(categories(&events), ["COMPLIANCE_EXTERNAL_CONFIG"]);
    let shown = events[0]["audit_request_body"]
        .as_str()
        .expect("a body as text");
    assert_eq!(serde_json::from_str::<Value>(shown).unwrap(), body());
    let mut fields: Vec<&str> = events[0]
        .as_object()
        .expect("an event")
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    // The fields of OpenSearch 3.10.1's event: no origin, layer or user.
    assert_eq!(
        fields,
        [
            "@timestamp",
            "audit_category",
            "audit_cluster_name",
            "audit_format_version",
            "audit_node_host_address",
            "audit_node_host_name",
            "audit_node_id",
            "audit_node_name",
            "audit_request_body",
        ]
    );
}

#[rstest]
#[case::audit_logging_off(config(false, true, true))]
#[case::compliance_off(config(true, false, true))]
#[case::external_config_off(config(true, true, false))]
fn a_change_that_turns_it_on_records_it_then(#[case] off: AuditConfig) {
    let (send, mut receive) = mpsc::channel(10);

    let auditor = Auditor::new(off, Node::default(), Some(send)).with_external_config(body());
    assert_eq!(events(&mut receive), Vec::<Value>::new());

    auditor.replace(config(true, true, true));
    auditor.replace(config(true, true, false));
    auditor.replace(config(true, true, true));
    assert_eq!(
        categories(&events(&mut receive)),
        ["COMPLIANCE_EXTERNAL_CONFIG"]
    );
}
