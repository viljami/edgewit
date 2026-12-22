//! Dashboards tenants (ADR 0091): `tenants.yml`, `/_plugins/_security/api/tenants`, and the tenants `authinfo` and
//! `api/account` show, as the security plugin answers them.

use axum::http::{HeaderName, HeaderValue};
use axum_test::TestServer;
use serde_json::{Value, json};

use super::{
    as_user,
    fixture::{Fixture, file, fixture_with},
};

const API: &str = "/_plugins/_security/api/tenants";

const TENANTS: &str = "
human_resources:
  description: People and payroll
";

const ROLES: &str = "
hr_editor:
  tenant_permissions:
    - tenant_patterns: [human_resources]
      allowed_actions: [kibana_all_write]
    - tenant_patterns: [global_tenant]
      allowed_actions: [kibana_all_read]
";

const MAPPING: &str = "
all_access:
  backend_roles: [admin]
hr_editor:
  users: [reader]
";

/// The test users, `reader` mapped to `hr_editor`, with `tenants.yml` defining `human_resources`.
fn tenants() -> Fixture {
    let roles = format!("{}{ROLES}", super::ROLES);
    fixture_with(
        &[
            ("tenants.yml", file("tenants", TENANTS)),
            ("roles.yml", file("roles", &roles)),
            ("roles_mapping.yml", file("rolesmapping", MAPPING)),
        ],
        |_| None,
    )
}

async fn get(server: &TestServer, user: &str, path: &str, tenant: Option<&str>) -> (u16, Value) {
    let (name, value) = as_user(user);
    let mut request = server.get(path).add_header(name, value);
    if let Some(tenant) = tenant {
        request = request.add_header(
            HeaderName::from_static("securitytenant"),
            HeaderValue::from_str(tenant).expect("header"),
        );
    }
    let response = request.await;
    (response.status_code().as_u16(), response.json())
}

#[tokio::test]
async fn tenants_lists_the_defined_and_the_built_in_tenants() {
    let fixture = tenants();

    let (status, body) = get(&fixture.server, "admin", API, None).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({
            "global_tenant": {
                "reserved": true, "hidden": false, "static": true, "description": "Global tenant"
            },
            "human_resources": {
                "reserved": false, "hidden": false, "static": false, "description": "People and payroll"
            },
        })
    );
}

#[tokio::test]
async fn a_tenant_is_created_changed_and_deleted() {
    let fixture = tenants();
    let (name, value) = as_user("admin");
    let server = &fixture.server;

    let created = server
        .put(&format!("{API}/finance"))
        .add_header(name.clone(), value.clone())
        .json(&json!({"description": "Money"}))
        .await;
    let patched = server
        .patch(&format!("{API}/finance"))
        .add_header(name.clone(), value.clone())
        .json(&json!([{"op": "replace", "path": "/description", "value": "Budgets"}]))
        .await;
    let (_, shown) = get(server, "admin", &format!("{API}/finance"), None).await;
    let deleted = server
        .delete(&format!("{API}/finance"))
        .add_header(name.clone(), value.clone())
        .await;
    let (gone, _) = get(server, "admin", &format!("{API}/finance"), None).await;

    assert_eq!(created.status_code().as_u16(), 201, "{}", created.text());
    assert_eq!(
        created.json::<Value>(),
        json!({"status": "CREATED", "message": "'finance' created."})
    );
    assert_eq!(patched.status_code().as_u16(), 200, "{}", patched.text());
    assert_eq!(shown["finance"]["description"], "Budgets");
    assert_eq!(deleted.status_code().as_u16(), 200, "{}", deleted.text());
    assert_eq!(gone, 404);
}

#[tokio::test]
async fn the_global_tenant_cannot_be_changed() {
    let fixture = tenants();
    let (name, value) = as_user("admin");

    let response = fixture
        .server
        .put(&format!("{API}/global_tenant"))
        .add_header(name, value)
        .json(&json!({"description": "Mine"}))
        .await;

    assert_eq!(response.status_code().as_u16(), 403, "{}", response.text());
    assert_eq!(
        response.json::<Value>(),
        json!({"status": "FORBIDDEN", "message": "Resource 'global_tenant' is static."})
    );
}

#[tokio::test]
async fn a_tenant_takes_only_a_description() {
    let fixture = tenants();
    let (name, value) = as_user("admin");

    let response = fixture
        .server
        .put(&format!("{API}/finance"))
        .add_header(name, value)
        .json(&json!({"description": "Money", "owner": "kirk"}))
        .await;

    assert_eq!(response.status_code().as_u16(), 400, "{}", response.text());
    assert_eq!(response.json::<Value>()["invalid_keys"]["keys"], "owner");
}

#[tokio::test]
async fn authinfo_shows_the_tenants_and_the_requested_one() {
    let fixture = tenants();

    let (status, body) = get(
        &fixture.server,
        "reader",
        "/_plugins/_security/authinfo",
        Some("human_resources"),
    )
    .await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["user_requested_tenant"], "human_resources");
    assert_eq!(
        body["tenants"],
        json!({"global_tenant": false, "human_resources": true, "reader": true})
    );
}

#[tokio::test]
async fn the_account_shows_the_tenants() {
    let fixture = tenants();

    let (status, body) = get(
        &fixture.server,
        "reader",
        "/_plugins/_security/api/account",
        None,
    )
    .await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["user_requested_tenant"], Value::Null);
    assert_eq!(
        body["tenants"],
        json!({"global_tenant": false, "human_resources": true, "reader": true})
    );
}
