//! The security layer in front of the whole API: credentials, permissions, item checks in bodies and the security
//! plugin's REST API (ADR 0032). Every password and hash here is fake.

use std::{fs, sync::Arc};

use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum_test::{TestResponse, TestServer};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_core::{catalog::Catalog, engine::Engine};
use edgewit_security::Security;
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{Layer, protect, store};
use crate::config::security::Security as Settings;

/// The password of every test user.
const PASSWORD: &str = "test-password";

/// A password the default policy accepts, and obviously fake.
const NEW_PASSWORD: &str = "changeme-Correct-Horse-7";

/// A bcrypt hash of [`PASSWORD`] with 4 rounds, so tests stay fast.
const HASH: &str = "$2b$04$kvQPRrRp1LwUqzrRiFrPM.sKVcgLzfN4eU9FDAxiVI6CkPnOvOefS";

const USERS: &str = "
admin:
  hash: HASH
  backend_roles: [admin]
reader:
  hash: HASH
writer:
  hash: HASH
indexonly:
  hash: HASH
  opendistro_security_roles: [index_reader]
";

const ROLES: &str = "
logs_reader:
  cluster_permissions: [cluster_composite_ops_ro]
  index_permissions:
    - index_patterns: ['logs-*']
      allowed_actions: [read]
index_reader:
  index_permissions:
    - index_patterns: ['logs-*']
      allowed_actions: [read]
logs_writer:
  cluster_permissions: [cluster_composite_ops, 'indices:data/read/scroll/clear']
  index_permissions:
    - index_patterns: ['logs-*']
      allowed_actions: [crud, create_index]
";

const MAPPING: &str = "
all_access:
  backend_roles: [admin]
logs_reader:
  users: [reader]
logs_writer:
  users: [writer]
";

/// A server with the full API behind the layer, seeded from YAML files, and the directories it lives in.
struct Fixture {
    server: TestServer,
    _dirs: (TempDir, TempDir),
}

fn file(kind: &str, body: &str) -> String {
    format!(
        "_meta:\n  type: {kind}\n  config_version: 2\n{}",
        body.replace("HASH", HASH)
    )
}

fn fixture() -> Fixture {
    let config_dir = tempfile::tempdir().expect("config dir");
    fs::write(
        config_dir.path().join("internal_users.yml"),
        file("internalusers", USERS),
    )
    .expect("users");
    fs::write(config_dir.path().join("roles.yml"), file("roles", ROLES)).expect("roles");
    fs::write(
        config_dir.path().join("roles_mapping.yml"),
        file("rolesmapping", MAPPING),
    )
    .expect("mapping");
    let data_dir = tempfile::tempdir().expect("data dir");
    let settings = Settings {
        enabled: true,
        config_dir: Some(config_dir.path().to_owned()),
        ..Settings::default()
    };
    let (config, store) = store::load(&settings, data_dir.path(), None).expect("load");
    let catalog = Arc::new(Catalog::open(data_dir.path()).expect("catalog"));
    let engine = Arc::new(Engine::new(catalog, data_dir.path(), 15 << 20));
    engine.recover().expect("recover");
    let security = Arc::new(Security::new(config, settings.policy()));
    let layer = Arc::new(Layer::new(security, Arc::clone(&engine), store, &settings));
    let server = TestServer::new(protect(crate::app(engine), layer));
    Fixture {
        server,
        _dirs: (config_dir, data_dir),
    }
}

fn as_user(user: &str) -> (HeaderName, HeaderValue) {
    as_login(user, PASSWORD)
}

fn as_login(user: &str, password: &str) -> (HeaderName, HeaderValue) {
    let value = format!("Basic {}", STANDARD.encode(format!("{user}:{password}")));
    (
        header::AUTHORIZATION,
        HeaderValue::from_str(&value).expect("header"),
    )
}

/// Creates `logs-a` and `secret` as the admin.
async fn indices(server: &TestServer) {
    for index in ["logs-a", "secret"] {
        let (name, value) = as_user("admin");
        server
            .put(&format!("/{index}"))
            .add_header(name, value)
            .json(&json!({"mappings": {"properties": {"msg": {"type": "keyword"}}}}))
            .await
            .assert_status_ok();
    }
}

fn reason(response: &TestResponse) -> String {
    response.json::<Value>()["error"]["reason"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[rstest]
#[case::no_credentials(None)]
#[case::wrong_password(Some(("reader", "wrong-password")))]
#[case::unknown_user(Some(("nobody", PASSWORD)))]
#[tokio::test]
async fn requests_without_valid_credentials_get_a_basic_challenge(
    #[case] login: Option<(&str, &str)>,
) {
    let fixture = fixture();
    let mut request = fixture.server.get("/_cat/indices");
    if let Some((user, password)) = login {
        let (name, value) = as_login(user, password);
        request = request.add_header(name, value);
    }

    let response = request.await;

    response.assert_status(StatusCode::UNAUTHORIZED);
    response.assert_text("Unauthorized");
    assert_eq!(
        response.header(header::WWW_AUTHENTICATE),
        r#"Basic realm="OpenSearch Security""#
    );
}

#[tokio::test]
async fn only_the_security_health_check_needs_no_credentials() {
    let fixture = fixture();

    fixture
        .server
        .get("/_plugins/_security/health")
        .await
        .assert_status_ok();
}

/// As OpenSearch with anonymous access off, its default: load balancers probe with a user, or the security health.
#[rstest]
#[case::root("/")]
#[case::cluster_health("/_cluster/health")]
#[case::below_the_security_health("/_plugins/_security/health/x")]
#[tokio::test]
async fn other_probes_need_credentials(#[case] path: &str) {
    let fixture = fixture();

    let response = fixture.server.get(path).await;

    response.assert_status(StatusCode::UNAUTHORIZED);
    response.assert_text("Unauthorized");
}

#[tokio::test]
async fn a_role_grants_its_indices_and_nothing_else() {
    let fixture = fixture();
    indices(&fixture.server).await;
    let (name, value) = as_user("reader");

    fixture
        .server
        .get("/logs-a/_search")
        .add_header(name.clone(), value.clone())
        .await
        .assert_status_ok();
    let denied = fixture
        .server
        .get("/secret/_search")
        .add_header(name, value)
        .await;

    denied.assert_status(StatusCode::FORBIDDEN);
    assert_eq!(
        denied.json::<Value>()["error"]["type"],
        "security_exception"
    );
    assert_eq!(
        reason(&denied),
        "no permissions for [indices:data/read/search] and User [name=reader, backend_roles=[], requestedTenant=null]"
    );
}

#[tokio::test]
async fn msearch_needs_its_cluster_permission() {
    let fixture = fixture();
    indices(&fixture.server).await;
    let (name, value) = as_user("writer");

    let response = fixture
        .server
        .post("/_msearch")
        .add_header(name, value)
        .content_type("application/x-ndjson")
        .text("{\"index\":\"logs-a\"}\n{}\n")
        .await;

    response.assert_status_ok();
}

#[tokio::test]
async fn a_reader_without_cluster_permissions_cannot_msearch() {
    let fixture = fixture();
    let (name, value) = as_user("indexonly");

    let response = fixture
        .server
        .post("/_msearch")
        .add_header(name, value)
        .content_type("application/x-ndjson")
        .text("{\"index\":\"logs-a\"}\n{}\n")
        .await;

    response.assert_status(StatusCode::FORBIDDEN);
    assert!(reason(&response).starts_with("no permissions for [indices:data/read/msearch]"));
}

#[rstest]
#[case::create_index("PUT", "/logs-b")]
#[case::delete_index("DELETE", "/logs-a")]
#[case::cluster_settings("PUT", "/_cluster/settings")]
#[case::unknown_endpoint("GET", "/_not_an_endpoint")]
#[tokio::test]
async fn a_reader_cannot_change_anything(#[case] method: &str, #[case] path: &str) {
    let fixture = fixture();
    indices(&fixture.server).await;
    let (name, value) = as_user("reader");
    let method = method.parse().expect("method");

    let response = fixture
        .server
        .method(method, path)
        .add_header(name, value)
        .json(&json!({}))
        .await;

    response.assert_status(StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_writer_creates_its_own_indices_only() {
    let fixture = fixture();
    let (name, value) = as_user("writer");

    fixture
        .server
        .put("/logs-new")
        .add_header(name.clone(), value.clone())
        .await
        .assert_status_ok();
    fixture
        .server
        .put("/other")
        .add_header(name, value)
        .await
        .assert_status(StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn bulk_items_on_forbidden_indices_fail_alone() {
    let fixture = fixture();
    indices(&fixture.server).await;
    let (name, value) = as_user("writer");
    let body = concat!(
        "{\"index\":{\"_index\":\"logs-a\",\"_id\":\"1\"}}\n{\"msg\":\"kept\"}\n",
        "{\"index\":{\"_index\":\"secret\",\"_id\":\"2\"}}\n{\"msg\":\"refused\"}\n",
        "{\"index\":{\"_index\":\"logs-a\",\"_id\":\"3\"}}\n{\"msg\":\"kept\"}\n",
    );

    let response = fixture
        .server
        .post("/_bulk")
        .add_header(name, value)
        .content_type("application/x-ndjson")
        .text(body)
        .await;

    response.assert_status_ok();
    let reply: Value = response.json();
    assert_eq!(reply["errors"], true);
    let statuses: Vec<&Value> = reply["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| &item["index"]["status"])
        .collect();
    assert_eq!(statuses, [&json!(201), &json!(403), &json!(201)]);
    assert_eq!(reply["items"][1]["index"]["_index"], "secret");
    assert_eq!(
        reply["items"][1]["index"]["error"]["type"],
        "security_exception"
    );
}

#[tokio::test]
async fn msearch_answers_forbidden_searches_with_their_own_error() {
    let fixture = fixture();
    indices(&fixture.server).await;
    let (name, value) = as_user("reader");
    let body = "{\"index\":\"secret\"}\n{}\n{\"index\":\"logs-a\"}\n{}\n";

    let response = fixture
        .server
        .post("/_msearch")
        .add_header(name, value)
        .content_type("application/x-ndjson")
        .text(body)
        .await;

    response.assert_status_ok();
    let reply: Value = response.json();
    assert_eq!(reply["responses"][0]["status"], 403);
    assert_eq!(reply["responses"][1]["status"], 200);
}

#[tokio::test]
async fn authinfo_names_the_user_and_its_roles() {
    let fixture = fixture();
    let (name, value) = as_user("admin");

    let response = fixture
        .server
        .get("/_plugins/_security/authinfo")
        .add_header(name, value)
        .await;

    response.assert_status_ok();
    let info: Value = response.json();
    assert_eq!(info["user_name"], "admin");
    assert_eq!(info["backend_roles"], json!(["admin"]));
    assert_eq!(info["roles"], json!(["all_access"]));
}

#[tokio::test]
async fn the_admin_adds_a_user_who_can_then_sign_in() {
    let fixture = fixture();
    let (name, value) = as_user("admin");

    let created = fixture
        .server
        .put("/_plugins/_security/api/internalusers/analyst")
        .add_header(name, value)
        .json(&json!({"password": NEW_PASSWORD, "opendistro_security_roles": ["logs_reader"]}))
        .await;

    created.assert_status(StatusCode::CREATED);
    created.assert_json(&json!({"status": "CREATED", "message": "'analyst' created."}));
    let (name, value) = as_login("analyst", NEW_PASSWORD);
    let info: Value = fixture
        .server
        .get("/_plugins/_security/authinfo")
        .add_header(name, value)
        .await
        .json();
    assert_eq!(info["roles"], json!(["logs_reader"]));
}

#[tokio::test]
async fn users_without_api_access_cannot_read_the_configuration() {
    let fixture = fixture();
    let (name, value) = as_user("reader");

    let response = fixture
        .server
        .get("/_plugins/_security/api/internalusers")
        .add_header(name, value)
        .await;

    response.assert_status(StatusCode::FORBIDDEN);
    assert_eq!(response.json::<Value>()["status"], "FORBIDDEN");
}

#[tokio::test]
async fn the_configuration_never_shows_a_hash() {
    let fixture = fixture();
    let (name, value) = as_user("admin");

    let users: Value = fixture
        .server
        .get("/_plugins/_security/api/internalusers/reader")
        .add_header(name, value)
        .await
        .json();

    assert_eq!(users["reader"]["hash"], "");
}

#[tokio::test]
async fn a_user_changes_its_own_password() {
    let fixture = fixture();
    let (name, value) = as_user("reader");

    let response = fixture
        .server
        .put("/_plugins/_security/api/account")
        .add_header(name, value)
        .json(&json!({"current_password": PASSWORD, "password": NEW_PASSWORD}))
        .await;

    response.assert_status_ok();
    let (name, value) = as_user("reader");
    fixture
        .server
        .get("/logs-a/_search")
        .add_header(name, value)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

#[test]
fn every_documented_endpoint_has_a_permission() {
    let document = crate::documented_routes().into_openapi();
    let placeholder = regex::Regex::new(r"\{[^}]+\}").expect("regex");
    let mut unclassified = Vec::new();
    for (path, item) in &document.paths.paths {
        let concrete = placeholder.replace_all(path, "x");
        let methods = [
            ("GET", item.get.is_some()),
            ("PUT", item.put.is_some()),
            ("POST", item.post.is_some()),
            ("DELETE", item.delete.is_some()),
            ("HEAD", item.head.is_some()),
            ("PATCH", item.patch.is_some()),
        ];
        for (method, _) in methods.iter().filter(|(_, present)| *present) {
            let access = edgewit_security::action::classify(method, &concrete);
            if let edgewit_security::action::Access::Check(required) = &access
                && required
                    .cluster
                    .contains(&edgewit_security::action::UNCLASSIFIED)
            {
                unclassified.push(format!("{method} {path}"));
            }
        }
    }

    assert!(document.paths.paths.len() > 50, "the routes were not read");
    assert_eq!(unclassified, Vec::<String>::new());
}

#[rstest::rstest]
#[case::edgewit_only(&[("EDGEWIT_INITIAL_ADMIN_PASSWORD", "ours")], Some("ours"))]
#[case::opensearch_only(&[("OPENSEARCH_INITIAL_ADMIN_PASSWORD", "theirs")], Some("theirs"))]
#[case::edgewit_wins(&[("EDGEWIT_INITIAL_ADMIN_PASSWORD", "ours"), ("OPENSEARCH_INITIAL_ADMIN_PASSWORD", "theirs")], Some("ours"))]
#[case::empty_is_unset(&[("EDGEWIT_INITIAL_ADMIN_PASSWORD", ""), ("OPENSEARCH_INITIAL_ADMIN_PASSWORD", "theirs")], Some("theirs"))]
#[case::neither(&[], None)]
fn the_initial_admin_password_comes_from_either_variable(
    #[case] vars: &[(&str, &str)],
    #[case] expected: Option<&str>,
) {
    let found = super::initial_admin_password(|name| {
        vars.iter()
            .find(|(var, _)| *var == name)
            .map(|(_, value)| (*value).to_owned())
    });
    assert_eq!(found.as_deref(), expected);
}

mod changes;
mod restricted;
mod scrolls;
