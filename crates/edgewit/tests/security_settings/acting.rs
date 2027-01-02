//! `plugins.security.authcz.rest_impersonation_user.*`, and the passwords that
//! `plugins.security.restapi.password_validation_regex` lets users have.

use serde_json::{Value, json};

use crate::node::{Node, PASSWORD, command};

#[tokio::test]
async fn a_user_acts_as_those_it_may_act_as() {
    let node = Node::start().await.with_people().await;
    let whoami = "GET /_plugins/_security/authinfo";

    for (user, other, expected) in [
        ("boss", "ann", "ann"),
        ("boss", "wor1", "wor1"),
        ("boss", "", "boss"),
        ("boss", "ghost", "No such user:ghost"),
        ("boss", "worx", "No such user:worx"),
        (
            "boss",
            "bob",
            "'boss' is not allowed to impersonate as 'bob'",
        ),
        (
            "boss",
            "boss",
            "'boss' is not allowed to impersonate as 'boss'",
        ),
        (
            "admin",
            "ann",
            "'admin' is not allowed to impersonate as 'ann'",
        ),
    ] {
        let (status, answer) = node.call_as(user, Some(other), whoami, &Value::Null).await;
        if expected.contains(' ') {
            let refused = json!({"error": {"status": "error", "reason": expected}});
            assert_eq!((status, answer), (403, refused), "{user} as {other}");
        } else {
            assert_eq!(answer["user_name"], expected, "{user} as {other}");
        }
    }

    // It has the roles of the other, and only those.
    let search = "GET /people/_search?sort=_id";
    let (_, as_ann) = node
        .call_as("boss", Some("ann"), search, &Value::Null)
        .await;
    assert_eq!(as_ann["hits"]["total"]["value"], 2);
    let (status, _) = node
        .call_as("boss", Some("ann"), "GET /copies/_search", &Value::Null)
        .await;
    assert_eq!(status, 403);
    // A wrong password opens nothing.
    let (status, _) = node
        .call_as("nobody", Some("ann"), whoami, &Value::Null)
        .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn the_audit_log_names_who_acts_as_another() {
    let node = Node::start().await;
    node.call_as("boss", Some("ann"), "GET /_cluster/health", &Value::Null)
        .await;
    node.call("boss", "GET /_cluster/health", &Value::Null)
        .await;

    let mut seen = Vec::new();
    for _ in 0..100 {
        let log = std::fs::read_to_string(node.dir.path().join("out")).expect("its output");
        seen = log
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|event| event["audit_category"] == "AUTHENTICATED")
            .filter(|event| event["audit_rest_request_path"] == "/_cluster/health")
            .map(|event| {
                [
                    event["audit_request_effective_user"].clone(),
                    event["audit_request_initiating_user"].clone(),
                ]
            })
            .collect();
        if seen.len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    assert_eq!(json!(seen), json!([["ann", "boss"], ["boss", null]]));
}

#[tokio::test]
async fn a_new_password_fits_the_expression() {
    let node = Node::start().await;
    let refused = "400 Use 8 characters, a digit and a capital.";
    let user = "PUT /_plugins/_security/api/internalusers/new";

    for (password, expected) in [
        ("alllowercase99kettle", refused),
        ("Ab1", refused),
        ("Changeme-7-orbit", "201"),
        ("Password1", "400 Weak password"),
    ] {
        let body = json!({"password": password});
        assert_eq!(
            node.said("admin", user, &body).await,
            expected,
            "{password}"
        );
    }
    let own = json!({"current_password": PASSWORD, "password": "lowercase-9-words-xy"});
    assert_eq!(
        node.said("ann", "PUT /_plugins/_security/api/account", &own)
            .await,
        refused
    );
}

#[tokio::test]
async fn a_node_with_an_unreadable_expression_does_not_start() {
    let node = Node::start().await;

    let output = command(node.dir.path())
        .env("plugins.security.restapi.password_validation_regex", "(")
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .expect("run edgewit");

    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{said}");
    assert!(
        said.contains("security.password_validation_regex"),
        "{said}"
    );
}
