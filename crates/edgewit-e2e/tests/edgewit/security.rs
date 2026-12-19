//! Users and roles on the released image (ADR 0032): the initial admin, a user it adds through the security REST API,
//! that user's limits, the open health checks and the startup refusal without any user.
//!
//! Each test starts its own container from `EDGEWIT_IMAGE`. Every password is obviously fake.

use reqwest::{Client, StatusCode, header};
use serde_json::{Value, json};

use crate::container::Container;

const ENABLED_ENV: &str = "EDGEWIT_SECURITY__ENABLED=true";
const ADMIN_PASSWORD: &str = "changeme-Correct-Horse-7";
const USER_PASSWORD: &str = "changeme-Battery-Staple-9";

/// A container with security on and the initial admin, set by OpenSearch's own variables, and its base URL once
/// `GET /` answers.
async fn start() -> (Container, String) {
    let admin_env = format!("OPENSEARCH_INITIAL_ADMIN_PASSWORD={ADMIN_PASSWORD}");
    let args = [
        "-e",
        "plugins.security.disabled=false",
        "-e",
        &admin_env,
        "-p",
        "127.0.0.1::9200",
    ];
    let container = Container::start(&args, &[]).await;
    assert_eq!(container.wait_for_root(9200).await, 200);
    let base = format!("http://127.0.0.1:{}", container.host_port(9200).await);
    (container, base)
}

#[tokio::test]
async fn the_admin_adds_a_reader_who_reads_only_its_indices() {
    let (container, base) = start().await;
    let client = Client::new();
    let admin =
        |request: reqwest::RequestBuilder| request.basic_auth("admin", Some(ADMIN_PASSWORD));
    for index in ["logs-a", "secret"] {
        let created = admin(client.put(format!("{base}/{index}")))
            .send()
            .await
            .expect("create");
        assert_eq!(created.status(), StatusCode::OK, "{index}");
    }
    let role = admin(client.put(format!("{base}/_plugins/_security/api/roles/logs_reader")))
        .json(&json!({
            "cluster_permissions": ["cluster_composite_ops_ro"],
            "index_permissions": [{"index_patterns": ["logs-*"], "allowed_actions": ["read"]}]
        }))
        .send()
        .await
        .expect("role");
    assert_eq!(role.status(), StatusCode::CREATED);
    let user = admin(client.put(format!(
        "{base}/_plugins/_security/api/internalusers/analyst"
    )))
    .json(&json!({"password": USER_PASSWORD, "opendistro_security_roles": ["logs_reader"]}))
    .send()
    .await
    .expect("user");
    assert_eq!(user.status(), StatusCode::CREATED);

    let analyst = |path: &str| {
        client
            .get(format!("{base}{path}"))
            .basic_auth("analyst", Some(USER_PASSWORD))
    };
    let allowed = analyst("/logs-a/_search").send().await.expect("search");
    let denied = analyst("/secret/_search").send().await.expect("search");

    assert_eq!(allowed.status(), StatusCode::OK);
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let error: Value = denied.json().await.expect("json");
    assert_eq!(error["error"]["type"], "security_exception");
    let logs = container.logs().await;
    for secret in [ADMIN_PASSWORD, USER_PASSWORD] {
        assert!(!logs.contains(secret), "a password is in the logs:\n{logs}");
    }
}

#[tokio::test]
async fn wrong_credentials_get_a_challenge_and_a_log_line() {
    let (container, base) = start().await;

    let response = Client::new()
        .get(format!("{base}/_cat/indices"))
        .basic_auth("admin", Some("wrong-password"))
        .send()
        .await
        .expect("request");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        response.headers()[header::WWW_AUTHENTICATE],
        r#"Basic realm="OpenSearch Security""#
    );
    let logs = container.logs().await;
    assert!(logs.contains("failed login for user \"admin\""), "{logs}");
    assert!(!logs.contains("wrong-password"), "{logs}");
}

#[tokio::test]
async fn health_checks_stay_open() {
    let (_container, base) = start().await;

    for path in ["/", "/_cluster/health", "/_plugins/_security/health"] {
        let response = Client::new()
            .get(format!("{base}{path}"))
            .send()
            .await
            .expect("request");
        assert_eq!(response.status(), StatusCode::OK, "{path}");
    }
}

#[tokio::test]
async fn security_without_any_user_stops_at_startup() {
    let container = Container::start(&["-e", ENABLED_ENV], &[]).await;

    let code = container.docker("wait", &[]).await;

    assert_eq!(code.trim(), "1");
    let logs = container.logs().await;
    assert!(
        logs.contains("there is no internal user: add internal_users.yml to security.config_dir, or set OPENSEARCH_INITIAL_ADMIN_PASSWORD for the first start"),
        "{logs}"
    );
}
