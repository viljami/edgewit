//! Security changes through the REST API in a cluster (ADR 0099): with `security.source = "api"`, a user, a role
//! mapping or an API key made on one node signs in on every node, and a revoked key on none.
//! Failed logins count on every node too (ADR 0170).

use std::{
    path::Path,
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_security::lockout::ALLOWED_TRIES;
use http::{HeaderValue, Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, SETTLE, tls::certificates};

/// The bcrypt hash of `test-password`, at the lowest cost, for speed.
const HASH: &str = "$2b$04$kvQPRrRp1LwUqzrRiFrPM.sKVcgLzfN4eU9FDAxiVI6CkPnOvOefS";

pub(super) fn login(user: &str, password: &str) -> HeaderValue {
    let encoded = STANDARD.encode(format!("{user}:{password}"));
    HeaderValue::from_str(&format!("Basic {encoded}")).expect("header")
}

/// Mutual TLS between the nodes, security on and changed through the REST API, seeded from the same files on every
/// node, with API keys on.
pub(super) fn through_the_api(dir: &Path) -> Vec<(String, String)> {
    let config = dir.join("security");
    std::fs::create_dir_all(&config).expect("security dir");
    let files = [
        (
            "internal_users.yml",
            "internalusers",
            format!("admin:\n  hash: \"{HASH}\"\n  backend_roles: [admin]\n"),
        ),
        (
            "roles.yml",
            "roles",
            "keeper:\n  cluster_permissions: [\"restapi:admin/allowlist\", \"restapi:admin/nodesdn\", \"restapi:admin/config/update\"]\n"
                .to_owned(),
        ),
        (
            "roles_mapping.yml",
            "rolesmapping",
            "all_access:\n  backend_roles: [admin]\nkeeper:\n  backend_roles: [admin]\n".to_owned(),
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

/// The allowlist is one of the shared files (ADR 0420), and nodes do not check their own requests to each other.
#[tokio::test(flavor = "multi_thread")]
async fn every_node_answers_only_what_is_allowed() {
    let admin = login("admin", "test-password");
    let mut cluster = Cluster::start_as(through_the_api, Some(admin.clone())).await;
    let coordinator = cluster.node("c1");
    let count = cluster.nodes.len();
    let list = json!({"enabled": true, "requests": {"/_nodes/stats": ["GET"]}});
    let path = "/_plugins/_security/api/allowlist";
    let (status, answer) = cluster
        .call(coordinator, Method::PUT, path, Some(&list.to_string()))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let refused = health_everywhere(&mut cluster, admin).await;
    assert_eq!(refused, vec![StatusCode::FORBIDDEN; count]);
    let nodes = cluster.get(coordinator, "/_nodes/stats").await;
    assert_eq!(nodes["_nodes"]["successful"], count, "{nodes}");
}

/// The Dashboards settings that the REST API changed are one of the shared files (ADR 0421).
#[tokio::test(flavor = "multi_thread")]
async fn every_node_has_the_changed_dashboards_settings() {
    let admin = login("admin", "test-password");
    let cluster = Cluster::start_as(through_the_api, Some(admin)).await;
    let path = "/_plugins/_security/api/tenancy/config";
    let change = json!({"multitenancy_enabled": false}).to_string();
    let (status, answer) = cluster.call(1, Method::PUT, path, Some(&change)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    for at in 0..cluster.nodes.len() {
        let info = cluster.get(at, "/_plugins/_security/dashboardsinfo").await;
        assert_eq!(info["multitenancy_enabled"], false, "{at}: {info}");
    }
}

/// How users sign in is one of the shared files too (ADR 0422).
#[tokio::test(flavor = "multi_thread")]
async fn every_node_signs_users_in_the_changed_way() {
    let admin = login("admin", "test-password");
    let mut cluster = Cluster::start_as(through_the_api, Some(admin)).await;
    let path = "/config/dynamic/http/anonymous_auth_enabled";
    let turned_on = json!([{"op": "replace", "path": path, "value": true}]).to_string();
    let api = "/_plugins/_security/api/securityconfig";
    let (status, answer) = cluster.call(1, Method::PATCH, api, Some(&turned_on)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    cluster.auth = None;
    for at in 0..cluster.nodes.len() {
        let info = cluster.get(at, "/_plugins/_security/authinfo").await;
        assert_eq!(
            info["user_name"], "opendistro_security_anonymous",
            "{at}: {info}"
        );
    }
}

/// `DELETE api/cache` reaches every node (ADR 0364) as a file, which each forgets its sign-ins for.
#[tokio::test(flavor = "multi_thread")]
async fn every_node_forgets_the_sign_ins() {
    let cluster = Cluster::start_as(through_the_api, Some(login("admin", "test-password"))).await;
    let flushed =
        |at: usize| cluster.call(at, Method::DELETE, "/_plugins/_security/api/cache", None);
    let mut last = Vec::new();
    for at in [cluster.node("c1"), 0] {
        let (status, answer) = flushed(at).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let files = cluster.nodes.iter().map(|node| {
            let file = node.data_dir.join("_security/forgotten.json");
            std::fs::read_to_string(file).expect("the file on every node")
        });
        let files: Vec<String> = files.collect();
        assert!(files.iter().all(|file| *file == files[0]), "{files:?}");
        assert_ne!(files, last, "a new one each time");
        last = files;
    }
}

fn names(listed: &Value) -> Vec<&str> {
    listed
        .as_array()
        .expect("keys")
        .iter()
        .filter_map(|key| key["name"].as_str())
        .collect()
}

/// A client that spreads its guesses over the nodes gets as many as on one node (ADR 0170).
#[tokio::test(flavor = "multi_thread")]
async fn guesses_spread_over_the_nodes_block_the_client_on_every_node() {
    let right = login("admin", "test-password");
    let mut cluster = Cluster::start_as(through_the_api, Some(right.clone())).await;
    let nodes = cluster.nodes.len();

    cluster.auth = Some(login("admin", "wrong-password"));
    for guess in 1..ALLOWED_TRIES {
        let at = usize::try_from(guess).expect("fits") % nodes;
        let (status, _) = cluster.call(at, Method::GET, "/", None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let allowed = health_everywhere(&mut cluster, right.clone()).await;
    assert_eq!(allowed, vec![StatusCode::OK; nodes], "one guess is left");

    cluster.call(0, Method::GET, "/", None).await;
    let blocked = vec![StatusCode::UNAUTHORIZED; nodes];
    let deadline = Instant::now() + SETTLE;
    loop {
        let statuses = health_everywhere(&mut cluster, right.clone()).await;
        if statuses == blocked {
            break;
        }
        assert!(Instant::now() < deadline, "{statuses:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
