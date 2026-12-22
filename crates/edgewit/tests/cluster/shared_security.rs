//! Security changes through the REST API in a cluster (ADR 0099): with `security.source = "api"`, a user, a role
//! mapping or an API key made on one node signs in on every node, and a revoked key on none.

use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use http::{HeaderValue, Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, tls::certificates};

/// The bcrypt hash of `test-password`, at the lowest cost, for speed.
const HASH: &str = "$2b$04$kvQPRrRp1LwUqzrRiFrPM.sKVcgLzfN4eU9FDAxiVI6CkPnOvOefS";

fn login(user: &str, password: &str) -> HeaderValue {
    let encoded = STANDARD.encode(format!("{user}:{password}"));
    HeaderValue::from_str(&format!("Basic {encoded}")).expect("header")
}

/// Mutual TLS between the nodes, security on and changed through the REST API, seeded from the same files on every
/// node, with API keys on.
fn through_the_api(dir: &Path) -> Vec<(String, String)> {
    let config = dir.join("security");
    std::fs::create_dir_all(&config).expect("security dir");
    let files = [
        (
            "internal_users.yml",
            "internalusers",
            format!("admin:\n  hash: \"{HASH}\"\n  backend_roles: [admin]\n"),
        ),
        (
            "roles_mapping.yml",
            "rolesmapping",
            "all_access:\n  backend_roles: [admin]\n".to_owned(),
        ),
    ];
    for (file, kind, body) in files {
        let text = format!("_meta:\n  type: {kind}\n  config_version: 2\n{body}");
        std::fs::write(config.join(file), text).expect("security file");
    }
    let mut env = certificates(dir);
    env.extend([
        ("EDGEWIT_SECURITY__ENABLED".to_owned(), "true".to_owned()),
        ("EDGEWIT_SECURITY__SOURCE".to_owned(), "api".to_owned()),
        (
            "EDGEWIT_SECURITY__CONFIG_DIR".to_owned(),
            config.display().to_string(),
        ),
        (
            "EDGEWIT_SECURITY__API_TOKENS__ENABLED".to_owned(),
            "true".to_owned(),
        ),
    ]);
    env
}

/// The status of `GET /_cluster/health` on every node with `auth`.
async fn health_everywhere(cluster: &mut Cluster, auth: HeaderValue) -> Vec<StatusCode> {
    let saved = cluster.auth.replace(auth);
    let mut statuses = Vec::new();
    for at in 0..cluster.nodes.len() {
        let (status, _) = cluster
            .call(at, Method::GET, "/_cluster/health", None)
            .await;
        statuses.push(status);
    }
    cluster.auth = saved;
    statuses
}

#[tokio::test(flavor = "multi_thread")]
async fn a_user_and_an_api_key_made_on_one_node_sign_in_on_every_node() {
    let mut cluster =
        Cluster::start_as(through_the_api, Some(login("admin", "test-password"))).await;
    let every = vec![StatusCode::OK; cluster.nodes.len()];
    let coordinator = cluster.node("c1");

    let user = json!({"password": "Correct-Horse-Battery-9", "backend_roles": ["admin"]});
    let (status, created) = cluster
        .call(
            1,
            Method::PUT,
            "/_plugins/_security/api/internalusers/spock",
            Some(&user.to_string()),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let spock = login("spock", "Correct-Horse-Battery-9");
    assert_eq!(health_everywhere(&mut cluster, spock).await, every);

    let key = json!({
        "name": "pipeline",
        "duration_seconds": 86_400,
        "cluster_permissions": ["cluster_monitor"],
        "index_permissions": []
    });
    let (status, made) = cluster
        .call(
            coordinator,
            Method::POST,
            "/_plugins/_security/api/apitokens",
            Some(&key.to_string()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let token = made["token"].as_str().expect("token");
    let api_key = HeaderValue::from_str(&format!("ApiKey {token}")).expect("header");
    assert_eq!(
        health_everywhere(&mut cluster, api_key.clone()).await,
        every
    );
    let listed = cluster.get(2, "/_plugins/_security/api/apitokens").await;
    assert_eq!(names(&listed), ["pipeline"], "{listed}");

    let id = made["id"].as_str().expect("id");
    let (status, revoked) = cluster
        .call(
            0,
            Method::DELETE,
            &format!("/_plugins/_security/api/apitokens/{id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{revoked}");
    let refused = health_everywhere(&mut cluster, api_key).await;
    assert!(
        refused
            .iter()
            .all(|status| *status == StatusCode::UNAUTHORIZED),
        "{refused:?}"
    );
}

fn names(listed: &Value) -> Vec<&str> {
    listed
        .as_array()
        .expect("keys")
        .iter()
        .filter_map(|key| key["name"].as_str())
        .collect()
}
