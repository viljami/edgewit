//! Who may put one alias, and who may change the indices of a data stream: the names count wherever the request has
//! them, in its path or in its body.

use axum::http::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use super::{Fixture, NEW_PASSWORD, as_login, fixture, reason, restricted::admin};

/// The indices `own-1` and `secret`, and the user `ann`, who may change aliases and streams of `own-*` only.
async fn ann() -> Fixture {
    let fixture = fixture();
    let server = &fixture.server;
    for index in ["/own-1", "/secret"] {
        admin(server, "PUT", index, &json!({})).await;
    }
    let role = json!({"cluster_permissions": ["cluster_composite_ops"], "index_permissions": [
        {"index_patterns": ["own-*"], "allowed_actions": ["indices:admin/aliases", "indices:admin/data_stream/modify"]}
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

#[rstest]
#[case::both_permitted("own-s", "own-1", true)]
#[case::another_index("own-s", "secret", false)]
#[case::another_stream("secret-s", "own-1", false)]
#[tokio::test]
async fn a_change_needs_permission_on_the_stream_and_the_index(
    #[case] stream: &str,
    #[case] index: &str,
    #[case] allowed: bool,
) {
    let fixture = ann().await;
    let server = &fixture.server;
    let template = json!({"index_patterns": ["*-s"], "data_stream": {}});
    admin(server, "PUT", "/_index_template/s", &template).await;
    let dated = json!({"properties": {"@timestamp": {"type": "date"}}});
    for index in ["own-1", "secret"] {
        admin(server, "PUT", &format!("/{index}/_mapping"), &dated).await;
    }
    for stream in ["own-s", "secret-s"] {
        admin(
            server,
            "PUT",
            &format!("/_data_stream/{stream}"),
            &json!({}),
        )
        .await;
    }

    let (name, value) = as_login("ann", NEW_PASSWORD);
    let request = server.method(Method::POST, "/_data_stream/_modify");
    let body = json!({"actions": [{"add_backing_index": {"data_stream": stream, "index": index}}]});
    let answer = request.add_header(name, value).json(&body).await;
    if allowed {
        assert_eq!(answer.status_code(), StatusCode::OK, "{}", answer.text());
    } else {
        assert_eq!(answer.status_code(), StatusCode::FORBIDDEN);
        let why = reason(&answer);
        assert!(
            why.starts_with("no permissions for [indices:admin/data_stream/modify]"),
            "{why}"
        );
    }
}
