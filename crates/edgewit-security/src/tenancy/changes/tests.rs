//! What stays of the settings below a change, and of earlier changes.

use serde_json::json;

use super::{Changes, SignIn, from_value};
use crate::tenancy::Dashboards;

fn changes(text: &serde_json::Value) -> Changes {
    from_value(text.clone()).expect("changes")
}

fn everything() -> serde_json::Value {
    json!({
        "multitenancy_enabled": false,
        "private_tenant_enabled": false,
        "default_tenant": "finance",
        "sign_in_options": ["SAML"],
        "preferred_tenants": ["finance"],
    })
}

#[test]
fn a_change_replaces_only_what_it_names() {
    let settings = Dashboards {
        index: ".dashboards".to_owned(),
        server_username: "server".to_owned(),
        ..Dashboards::default()
    };
    assert_eq!(Changes::default().over(&settings), settings);
    let expected = Dashboards {
        multitenancy_enabled: false,
        private_tenant_enabled: false,
        default_tenant: "finance".to_owned(),
        sign_in_options: vec![SignIn::Saml],
        preferred_tenants: vec!["finance".to_owned()],
        ..settings.clone()
    };
    assert_eq!(changes(&everything()).over(&settings), expected);
}

#[test]
fn later_changes_win_over_earlier_ones() {
    let earlier = changes(&everything());
    assert_eq!(Changes::default().or(&earlier), earlier);
    let later = json!({
        "multitenancy_enabled": true,
        "private_tenant_enabled": true,
        "default_tenant": "global",
        "sign_in_options": ["BASIC", "OPENID"],
        "preferred_tenants": [],
    });
    let both = changes(&later).or(&earlier);
    assert_eq!(serde_json::to_value(both).expect("json"), later);
}

#[test]
fn only_what_was_changed_is_stored() {
    let one = json!({"private_tenant_enabled": false});
    let stored = serde_json::to_value(changes(&one)).expect("json");
    assert_eq!(stored, one);
    assert!(from_value(json!({"index": ".dashboards"})).is_err());
}
