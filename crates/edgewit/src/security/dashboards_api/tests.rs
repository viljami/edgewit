//! `PUT api/tenancy/config`: what changes with it, and who may.

use axum::http::{Method, StatusCode};
use axum_test::TestResponse;
use serde_json::{Value, json};

use crate::security::tests::{
    PASSWORD, as_login,
    fixture::{Fixture, file, fixture_with},
};

const API: &str = "/_plugins/_security/api/tenancy/config";

fn tenants() -> Fixture {
    let tenants = file("tenants", "human_resources: {}\n");
    fixture_with(&[("tenants.yml", tenants)], |_| None)
}

async fn ask(fixture: &Fixture, user: &str, method: Method, body: &Value) -> TestResponse {
    let (name, value) = as_login(user, PASSWORD);
    let request = fixture.server.method(method, API).add_header(name, value);
    request.json(body).await
}

/// What `path` answers the admin.
async fn seen(fixture: &Fixture, path: &str) -> Value {
    let (name, value) = as_login("admin", PASSWORD);
    let request = fixture.server.get(&format!("/_plugins/_security/{path}"));
    request.add_header(name, value).await.json()
}

#[tokio::test]
async fn a_change_is_in_force_at_once_and_kept() {
    let fixture = tenants();
    let change = json!({"default_tenant": "human_resources", "preferred_tenants": ["finance"]});
    let answer = ask(&fixture, "admin", Method::PUT, &change).await;
    answer.assert_status_ok();
    let change = json!({"private_tenant_enabled": false, "sign_in_options": ["BASIC"]});
    let answer = ask(&fixture, "admin", Method::PUT, &change).await;
    let expected = json!({
        "default_tenant": "human_resources",
        "private_tenant_enabled": false,
        "multitenancy_enabled": true,
        "sign_in_options": ["BASIC"],
        "preferred_tenants": ["finance"],
    });
    answer.assert_json(&expected);
    assert_eq!(seen(&fixture, "api/tenancy/config").await, expected);
    let info = seen(&fixture, "dashboardsinfo").await;
    let config = seen(&fixture, "api/securityconfig").await;
    let kibana = &config["config"]["dynamic"]["kibana"];
    for (name, value) in expected.as_object().expect("fields") {
        assert_eq!((&info[name], &kibana[name]), (value, value), "{name}");
    }

    let stored = fixture.dirs.1.path().join("_security/tenancy.json");
    let stored: Value =
        serde_json::from_slice(&std::fs::read(stored).expect("a file")).expect("json");
    // What nobody changed still follows the configuration.
    let mut changes = expected;
    changes
        .as_object_mut()
        .expect("fields")
        .remove("multitenancy_enabled");
    assert_eq!(stored, changes);
}

/// Users reach their private tenant only while there are private tenants.
#[tokio::test]
async fn requests_of_a_tenant_follow_the_change() {
    let fixture = tenants();
    let private = async || {
        let (name, value) = as_login("reader", PASSWORD);
        let request = fixture.server.get("/.kibana/_search");
        let request = request.add_header(name, value);
        let answer = request.add_header("securitytenant", "__user__").await;
        answer.status_code()
    };
    assert_ne!(private().await, StatusCode::FORBIDDEN);
    let off = json!({"private_tenant_enabled": false});
    ask(&fixture, "admin", Method::PUT, &off).await;
    assert_eq!(private().await, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_refused_change_leaves_everything() {
    let fixture = tenants();
    let before = seen(&fixture, "api/tenancy/config").await;
    let change = json!({"default_tenant": "nowhere", "multitenancy_enabled": false});
    for (user, status) in [
        ("admin", StatusCode::BAD_REQUEST),
        ("reader", StatusCode::FORBIDDEN),
    ] {
        let answer = ask(&fixture, user, Method::PUT, &change).await;
        assert_eq!(answer.status_code(), status);
        assert_eq!(seen(&fixture, "api/tenancy/config").await, before);
    }
}

#[tokio::test]
async fn there_are_no_other_methods() {
    let answer = ask(&tenants(), "admin", Method::DELETE, &json!({})).await;
    assert_eq!(answer.status_code(), StatusCode::METHOD_NOT_ALLOWED);
    assert!(answer.text().contains("allowed: [GET, PUT]"));
}
