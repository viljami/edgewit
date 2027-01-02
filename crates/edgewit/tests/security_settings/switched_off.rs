//! `plugins.security.restapi.endpoints_disabled.*`: requests of the security REST API that a role may not make.

use rstest::rstest;
use serde_json::{Value, json};

use crate::node::Node;

const API: &str = "/_plugins/_security/api";

#[rstest]
#[case::admin("admin", json!({"ACCOUNT": ["PUT"], "TENANTS": ["DELETE", "PATCH"]}))]
#[case::half("hal", json!({
    "ACCOUNT": ["PUT"], "ROLES": ["PUT", "DELETE"], "ROLESMAPPING": ["GET"], "TENANTS": ["DELETE", "PATCH"]
}))]
#[case::what_both_switch_off("hope", json!({
    "ACCOUNT": ["PUT"], "ROLES": ["PUT"], "TENANTS": ["DELETE", "PATCH"]
}))]
#[case::beside_a_role_without_a_list("allan", json!({
    "ACCOUNT": ["PUT"],
    "ROLES": ["GET", "PUT"],
    "INTERNALUSERS": ["GET", "POST", "PUT", "DELETE", "OPTIONS", "HEAD", "PATCH", "TRACE", "CONNECT"],
    "TENANTS": ["DELETE", "PATCH"],
}))]
#[tokio::test]
async fn what_is_switched_off_is_shown(#[case] user: &str, #[case] expected: Value) {
    let node = Node::start().await;
    let line = format!("GET {API}/permissionsinfo");

    let shown = node.ok(user, &line, &Value::Null).await;

    assert_eq!(shown["has_api_access"], true);
    assert_eq!(shown["disabled_endpoints"], expected);
}

/// Without a role for the REST API everything is switched off.
#[tokio::test]
async fn nothing_is_left_without_a_role() {
    let node = Node::start().await;
    let line = format!("GET {API}/permissionsinfo");

    let shown = node.ok("wor1", &line, &Value::Null).await;

    assert_eq!(shown["has_api_access"], false);
    let endpoints = shown["disabled_endpoints"].as_object().expect("endpoints");
    assert_eq!(endpoints.len(), 22);
    assert!(
        endpoints
            .values()
            .all(|methods| methods.as_array().is_some_and(|all| all.len() == 9)),
        "{endpoints:?}"
    );
}

/// Who asks for what, and the status, or the endpoint and method that are switched off.
const ASKED: &[(&str, &str, &str)] = &[
    ("quin", "GET roles/half", "ROLES and method GET"),
    ("quin", "PUT roles/new", "ROLES and method PUT"),
    ("quin", "DELETE roles/none", "404"),
    ("quin", "GET user/ann", "INTERNALUSERS and method GET"),
    (
        "quin",
        "PATCH internalusers",
        "INTERNALUSERS and method PATCH",
    ),
    (
        "quin",
        "POST internalusers/ann/authtoken",
        "INTERNALUSERS and method POST",
    ),
    ("quin", "GET rolesmapping/none", "404"),
    ("quin", "GET tenancy/config", "200"),
    ("quin", "DELETE cache", "200"),
    ("quin", "GET securityconfig", "200"),
    ("quin", "GET _upgrade_check", "200"),
    ("hal", "GET roles/half", "200"),
    (
        "hal",
        "GET rolesmapping/none",
        "ROLESMAPPING and method GET",
    ),
    ("hope", "GET roles/half", "200"),
    ("hope", "GET rolesmapping/none", "404"),
    ("hope", "PUT roles/new", "ROLES and method PUT"),
    ("allan", "GET roles/half", "ROLES and method GET"),
    ("admin", "DELETE tenants/none", "TENANTS and method DELETE"),
    ("admin", "GET tenants/none", "404"),
    // A permission for the endpoint helps against the list of a role, not against the one of everybody.
    ("rita", "GET roles/half", "200"),
    ("rita", "DELETE tenants/none", "TENANTS and method DELETE"),
];

#[tokio::test]
async fn what_is_switched_off_is_refused() {
    let node = Node::start().await;
    for (user, line, expected) in ASKED {
        let (method, path) = line.split_once(' ').expect("a method");
        let body = match method {
            "PUT" => json!({"cluster_permissions": ["*"]}),
            "PATCH" => json!([]),
            _ => Value::Null,
        };

        let (status, answer) = node
            .call(user, &format!("{method} {API}/{path}"), &body)
            .await;

        if expected.contains("method") {
            let roles = roles_of(user);
            assert_eq!(status, 403, "{user} {line}");
            assert_eq!(
                answer["message"],
                format!(
                    "No permission to access REST API: User {user} with Security roles [{roles}] does not have any access to endpoint {expected}"
                )
            );
        } else {
            assert_eq!(status.to_string(), *expected, "{user} {line}");
        }
    }
}

fn roles_of(user: &str) -> &'static str {
    match user {
        "quin" => "quarter",
        "hal" => "half",
        "hope" => "half, quarter",
        "allan" => "all_access, quarter",
        "rita" => "by_permission, quarter",
        _ => "all_access",
    }
}

/// `ACCOUNT` is shown, but everybody may change the own password.
#[tokio::test]
async fn the_own_account_stays_open() {
    let node = Node::start().await;
    let body = json!({"current_password": crate::node::PASSWORD, "password": "Another-Test-1"});

    node.ok("quin", &format!("PUT {API}/account"), &body).await;
}
