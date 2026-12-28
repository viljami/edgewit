//! Users and roles on the released image (ADR 0032): the initial admin, a user it adds through the security REST API,
//! that user's limits (document- and field-level security included), the one open health check, the startup refusal
//! without any user and the removed token.
//!
//! Each test starts its own container from `EDGEWIT_IMAGE`. Every password is obviously fake.

use reqwest::{Client, StatusCode, header};
use serde_json::{Value, json};

use crate::container::Container;

const ADMIN_PASSWORD: &str = "changeme-Correct-Horse-7";
const USER_PASSWORD: &str = "changeme-Battery-Staple-9";

/// A container with the image's default security and the initial admin from OpenSearch's own variable, and its base
/// URL once `GET /` answers (401: it needs credentials, as in OpenSearch).
async fn start() -> (Container, String) {
    let admin_env = format!("OPENSEARCH_INITIAL_ADMIN_PASSWORD={ADMIN_PASSWORD}");
    let container = Container::secured(&["-e", &admin_env, "-p", "127.0.0.1::9200"], &[]).await;
    assert_eq!(container.wait_for_root(9200).await, 401);
    let base = format!("http://127.0.0.1:{}", container.host_port(9200).await);
    (container, base)
}

#[tokio::test]
async fn the_admin_adds_a_reader_who_reads_only_what_its_role_shows() {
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
    for (id, team) in [("1", "ops"), ("2", "dev")] {
        let doc = json!({"team": team, "ssn": format!("ssn-of-{team}")});
        let indexed = admin(client.put(format!("{base}/logs-a/_doc/{id}?refresh=true")))
            .json(&doc)
            .send()
            .await
            .expect("index");
        assert_eq!(indexed.status(), StatusCode::CREATED);
    }
    let role = admin(client.put(format!("{base}/_plugins/_security/api/roles/logs_reader")))
        .json(&json!({
            "cluster_permissions": ["cluster_composite_ops_ro"],
            "index_permissions": [{
                "index_patterns": ["logs-*"],
                "dls": r#"{"term": {"team": "ops"}}"#,
                "fls": ["~ssn"],
                "allowed_actions": ["read"]
            }]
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
    let found: Value = allowed.json().await.expect("json");
    assert_eq!(found["hits"]["total"]["value"], 1);
    assert_eq!(found["hits"]["hits"][0]["_source"], json!({"team": "ops"}));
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
    let logs = container
        .logs_with(|line| line.contains("failed login for user \"admin\""))
        .await;
    assert!(!logs.contains("wrong-password"), "{logs}");
}

#[tokio::test]
async fn only_the_security_health_check_answers_without_credentials() {
    let (_container, base) = start().await;
    let get = |path: &str| Client::new().get(format!("{base}{path}")).send();

    for path in ["/", "/_cluster/health"] {
        let response = get(path).await.expect("request");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        assert_eq!(
            response.headers()[header::WWW_AUTHENTICATE],
            r#"Basic realm="OpenSearch Security""#,
            "{path}"
        );
    }
    let health = get("/_plugins/_security/health").await.expect("request");
    assert_eq!(health.status(), StatusCode::OK);
}

#[tokio::test]
async fn the_default_image_without_any_user_stops_at_startup() {
    let container = Container::secured(&[], &[]).await;

    let code = container.docker("wait", &[]).await;

    let logs = container.logs().await;
    assert_eq!(code.trim(), "1", "{logs}");
    assert!(
        logs.contains("there is no internal user: add internal_users.yml to security.config_dir, or set OPENSEARCH_INITIAL_ADMIN_PASSWORD for the first start"),
        "{logs}"
    );
}

/// The 2.x token is gone in 3.0; a container that still sets it stops and says what replaced it, without echoing it.
#[tokio::test]
async fn the_removed_token_stops_at_startup() {
    let container = Container::start(&["-e", "EDGEWIT_AUTH_TOKEN=test-token"], &[]).await;

    let code = container.docker("wait", &[]).await;

    let logs = container.logs().await;
    assert_eq!(code.trim(), "1", "{logs}");
    let removed = "EDGEWIT_AUTH_TOKEN is no longer supported: Edgewit 3.0 removed the token (auth.*); use \
                   security.enabled with internal users, as in OpenSearch (OPENSEARCH_INITIAL_ADMIN_PASSWORD creates \
                   the user admin), or DISABLE_SECURITY_PLUGIN=true. See Upgrading to 3.0";
    assert!(logs.contains(removed), "{logs}");
    assert!(!logs.contains("test-token"), "{logs}");
}
