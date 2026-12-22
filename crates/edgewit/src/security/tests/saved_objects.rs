//! Saved objects per Dashboards tenant (ADR 0091): with a `securitytenant` header, requests to `.kibana` run on the
//! tenant's own index, as the security plugin's multitenancy handler sends them there.

use axum::http::{HeaderName, HeaderValue};
use axum_test::{TestRequest, TestServer};
use serde_json::{Value, json};

use super::{
    as_user,
    fixture::{Fixture, file, fixture_with},
};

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

/// The tenant index of `human_resources`: `.kibana_<Java hashCode>_humanresources`.
const HR_INDEX: &str = ".kibana_1592542611_humanresources";

fn tenants() -> Fixture {
    let roles = format!("{}{ROLES}", super::ROLES);
    fixture_with(
        &[
            ("tenants.yml", file("tenants", "human_resources: {}\n")),
            ("roles.yml", file("roles", &roles)),
            ("roles_mapping.yml", file("rolesmapping", MAPPING)),
        ],
        |_| None,
    )
}

fn sent(request: TestRequest, user: &str, tenant: Option<&str>) -> TestRequest {
    let (name, value) = as_user(user);
    let request = request.add_header(name, value);
    match tenant {
        Some(tenant) => request.add_header(
            HeaderName::from_static("securitytenant"),
            HeaderValue::from_str(tenant).expect("header"),
        ),
        None => request,
    }
}

async fn put(
    server: &TestServer,
    user: &str,
    tenant: Option<&str>,
    id: &str,
    title: &str,
) -> (u16, Value) {
    let request = server
        .put(&format!("/.kibana/_doc/{id}?refresh=true"))
        .json(&json!({"title": title}));
    let response = sent(request, user, tenant).await;
    (response.status_code().as_u16(), response.json())
}

async fn titles(server: &TestServer, user: &str, tenant: Option<&str>) -> (u16, Vec<String>) {
    let response = sent(server.get("/.kibana/_search"), user, tenant).await;
    let body: Value = response.json();
    let mut titles: Vec<String> = body["hits"]["hits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|hit| hit["_source"]["title"].as_str().map(str::to_owned))
        .collect();
    titles.sort();
    (response.status_code().as_u16(), titles)
}

#[tokio::test]
async fn each_tenant_keeps_its_own_saved_objects() {
    let fixture = tenants();
    let server = &fixture.server;
    sent(server.put("/.kibana"), "admin", None)
        .await
        .assert_status_ok();

    let (global, _) = put(server, "admin", None, "g", "global dashboard").await;
    let (hr, written) = put(
        server,
        "reader",
        Some("human_resources"),
        "h",
        "hr dashboard",
    )
    .await;
    let (private, _) = put(server, "reader", Some("__user__"), "p", "my dashboard").await;

    assert_eq!((global, hr, private), (201, 201, 201), "{written}");
    assert_eq!(written["_index"], format!("{HR_INDEX}_1"));
    assert_eq!(
        titles(server, "reader", None).await,
        (200, vec!["global dashboard".to_owned()])
    );
    assert_eq!(
        titles(server, "reader", Some("human_resources")).await,
        (200, vec!["hr dashboard".to_owned()])
    );
    assert_eq!(
        titles(server, "reader", Some("__user__")).await,
        (200, vec!["my dashboard".to_owned()])
    );
}

#[tokio::test]
async fn a_tenant_index_is_created_with_its_alias() {
    let fixture = tenants();
    put(
        &fixture.server,
        "reader",
        Some("human_resources"),
        "h",
        "hr dashboard",
    )
    .await;

    let response = sent(
        fixture.server.get(&format!("/{HR_INDEX}/_alias")),
        "admin",
        Some("human_resources"),
    )
    .await;

    assert_eq!(
        response.json::<Value>(),
        json!({format!("{HR_INDEX}_1"): {"aliases": {HR_INDEX: {}}}})
    );
}

#[tokio::test]
async fn bulk_items_go_to_the_tenant_index() {
    let fixture = tenants();
    let body = concat!(
        r#"{"index":{"_index":".kibana","_id":"b"}}"#,
        "\n",
        r#"{"title":"bulk dashboard"}"#,
        "\n",
    );

    let response = sent(
        fixture.server.post("/_bulk?refresh=true"),
        "reader",
        Some("human_resources"),
    )
    .content_type("application/x-ndjson")
    .bytes(body.as_bytes().to_vec().into())
    .await;

    let answer: Value = response.json();
    assert_eq!(answer["errors"], false, "{answer}");
    let index = answer["items"][0]["index"]["_index"]
        .as_str()
        .unwrap_or_default();
    assert!(index.starts_with(HR_INDEX), "{answer}");
}

#[tokio::test]
async fn a_read_only_tenant_refuses_writes() {
    let fixture = tenants();
    sent(fixture.server.put("/.kibana"), "admin", None)
        .await
        .assert_status_ok();

    let (status, body) = put(&fixture.server, "reader", None, "g", "not allowed").await;

    assert_eq!(status, 403, "{body}");
    assert_eq!(body["error"]["type"], "security_exception");
}

#[tokio::test]
async fn a_tenant_without_a_grant_is_refused() {
    let fixture = tenants();

    let (status, _) = titles(&fixture.server, "writer", Some("human_resources")).await;

    assert_eq!(status, 403);
}

#[tokio::test]
async fn another_tenants_index_is_refused() {
    let fixture = tenants();
    put(
        &fixture.server,
        "admin",
        Some("human_resources"),
        "h",
        "hr dashboard",
    )
    .await;

    let response = sent(
        fixture.server.get(&format!("/{HR_INDEX}/_search")),
        "reader",
        Some("__user__"),
    )
    .await;

    assert_eq!(response.status_code().as_u16(), 403);
}

#[tokio::test]
async fn dashboardsinfo_shows_the_multitenancy_settings() {
    let fixture = tenants();

    let response = sent(
        fixture.server.get("/_plugins/_security/dashboardsinfo"),
        "reader",
        None,
    )
    .await;

    let body: Value = response.json();
    assert_eq!(body["user_name"], "reader");
    assert_eq!(body["multitenancy_enabled"], true);
    assert_eq!(body["private_tenant_enabled"], true);
    assert_eq!(body["default_tenant"], "");
    assert_eq!(body["opensearch_dashboards_index"], ".kibana");
    assert_eq!(body["opensearch_dashboards_server_user"], "kibanaserver");
}

#[tokio::test]
async fn tenancy_config_is_shown_to_security_admins_only() {
    let fixture = tenants();
    let path = "/_plugins/_security/api/tenancy/config";

    let admin = sent(fixture.server.get(path), "admin", None).await;
    let reader = sent(fixture.server.get(path), "reader", None).await;
    let change = sent(fixture.server.put(path), "admin", None)
        .json(&json!({"default_tenant": "human_resources"}))
        .await;

    assert_eq!(
        admin.json::<Value>(),
        json!({
            "default_tenant": "",
            "private_tenant_enabled": true,
            "multitenancy_enabled": true,
            "sign_in_options": [],
            "preferred_tenants": [],
        })
    );
    assert_eq!(reader.status_code().as_u16(), 403);
    assert_eq!(change.status_code().as_u16(), 400);
}
