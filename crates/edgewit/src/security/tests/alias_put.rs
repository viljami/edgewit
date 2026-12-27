//! Who may put one alias: the names count wherever the request has them, in its path or in its body.

use axum::http::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use super::{Fixture, NEW_PASSWORD, as_login, fixture, reason, restricted::admin};

/// The indices `own-1` and `secret`, and the user `ann`, who may change aliases of `own-*` only.
async fn ann() -> Fixture {
    let fixture = fixture();
    let server = &fixture.server;
    for index in ["/own-1", "/secret"] {
        admin(server, "PUT", index, &json!({})).await;
    }
    let role = json!({"cluster_permissions": ["cluster_composite_ops"], "index_permissions": [
        {"index_patterns": ["own-*"], "allowed_actions": ["indices:admin/aliases"]}
    ]});
    let api = "/_plugins/_security/api";
    admin(server, "PUT", &format!("{api}/roles/own"), &role).await;
    let user = json!({"password": NEW_PASSWORD, "opendistro_security_roles": ["own"]});
    admin(server, "PUT", &format!("{api}/internalusers/ann"), &user).await;
    fixture
}

#[rstest]
#[case::by_path("/own-1/_alias/own-a", json!({}), true)]
#[case::by_body("/_alias", json!({"index": "own-1", "alias": "own-a"}), true)]
#[case::plural("/own-1/_aliases/own-a", json!({}), true)]
#[case::name_alone("/_alias/own-a", json!({"index": "own-1"}), true)]
#[case::path_of_another("/secret/_alias/own-a", json!({}), false)]
#[case::body_over_the_path("/own-1/_alias/own-a", json!({"index": "secret"}), false)]
#[case::last_of_a_list("/own-1/_alias/own-a", json!({"index": ["own-1", "secret"]}), false)]
#[case::named_in_the_body("/_alias/own-a", json!({"index": "own-1,secret"}), false)]
#[case::another_alias("/own-1/_alias", json!({"alias": "secrets"}), false)]
#[case::alias_over_the_path("/own-1/_aliases/own-a", json!({"alias": "secrets"}), false)]
#[tokio::test]
async fn an_alias_needs_permission_on_the_names_that_count(
    #[case] path: &str,
    #[case] body: Value,
    #[case] allowed: bool,
) {
    let fixture = ann().await;
    let (name, value) = as_login("ann", NEW_PASSWORD);
    let request = fixture.server.method(Method::PUT, path);
    let answer = request.add_header(name, value).json(&body).await;
    let status = if allowed {
        StatusCode::OK
    } else {
        StatusCode::FORBIDDEN
    };
    assert_eq!(answer.status_code(), status, "{}", answer.text());
    if !allowed {
        let why = reason(&answer);
        assert!(
            why.starts_with("no permissions for [indices:admin/aliases]"),
            "{why}"
        );
    }
}
