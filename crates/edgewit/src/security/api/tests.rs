//! Service accounts and the older names of endpoints. The answers are those of OpenSearch 3.10.1.

use axum::http::{Method, StatusCode};
use axum_test::TestResponse;
use rstest::rstest;
use serde_json::{Value, json};

use crate::security::tests::{
    PASSWORD, as_login,
    fixture::{Fixture, fixture},
    reason,
};

const API: &str = "/_plugins/_security/api";

async fn ask(
    fixture: &Fixture,
    (user, password): (&str, &str),
    (method, path): (Method, &str),
    body: Option<Value>,
) -> TestResponse {
    let (name, value) = as_login(user, password);
    let request = fixture.server.method(method, &format!("{API}/{path}"));
    let request = request.add_header(name, value);
    match body {
        Some(body) => request.json(&body).await,
        None => request.await,
    }
}

async fn as_admin(fixture: &Fixture, request: (Method, &str), body: Option<Value>) -> TestResponse {
    ask(fixture, ("admin", PASSWORD), request, body).await
}

/// The names of the users that `path` lists.
async fn users(fixture: &Fixture, path: &str) -> Vec<String> {
    let listed: Value = as_admin(fixture, (Method::GET, path), None).await.json();
    listed.as_object().unwrap().keys().cloned().collect()
}

#[tokio::test]
async fn a_service_account_signs_in_with_its_last_token() {
    let fixture = fixture();
    let account = json!({"attributes": {"service": "true", "enabled": "true"}});
    let made = as_admin(
        &fixture,
        (Method::PUT, "internalusers/probe"),
        Some(account),
    )
    .await;
    assert_eq!(made.status_code(), StatusCode::CREATED);

    let mut tokens = Vec::new();
    for _ in 0..2 {
        let request = (Method::POST, "internalusers/probe/authtoken");
        let answer: Value = as_admin(&fixture, request, None).await.json();
        let message = answer["message"].as_str().unwrap();
        let (_, token) = message.rsplit_once("user=probe, password=").unwrap();
        tokens.push(token.to_owned());
    }

    let who = |token: String| {
        let fixture = &fixture;
        async move {
            let request = (Method::GET, "account");
            ask(fixture, ("probe", &token), request, None)
                .await
                .status_code()
        }
    };
    assert_eq!(who(tokens.remove(0)).await, StatusCode::UNAUTHORIZED);
    assert_eq!(who(tokens.remove(0)).await, StatusCode::OK);

    assert_eq!(
        users(&fixture, "internalusers?filterBy=service").await,
        ["probe"]
    );
    assert_eq!(users(&fixture, "user?filterBy=service").await, ["probe"]);
    let people = ["admin", "indexonly", "reader", "writer"];
    assert_eq!(
        users(&fixture, "internalusers?filterBy=internal").await,
        people
    );

    let unknown = (Method::GET, "internalusers/nobody?filterBy=service");
    let missing: Value = as_admin(&fixture, unknown, None).await.json();
    assert_eq!(missing["status"], "NOT_FOUND");
}

#[tokio::test]
async fn users_have_an_older_path() {
    let fixture = fixture();
    let body = json!({"password": "changeme-Correct-Horse-7", "backend_roles": ["a"]});
    let made = as_admin(&fixture, (Method::PUT, "user/kk"), Some(body)).await;
    made.assert_json(&json!({"status": "CREATED", "message": "'kk' created."}));

    let shown: Value = as_admin(&fixture, (Method::GET, "user/kk"), None)
        .await
        .json();
    assert_eq!(shown["kk"]["backend_roles"], json!(["a"]));
    assert!(users(&fixture, "user").await.contains(&"kk".to_owned()));

    let gone = as_admin(&fixture, (Method::DELETE, "user/kk"), None).await;
    gone.assert_json(&json!({"status": "OK", "message": "'kk' deleted."}));
    let token = as_admin(&fixture, (Method::POST, "user/kk/authtoken"), None).await;
    assert_eq!(token.status_code(), StatusCode::NOT_IMPLEMENTED);
}

#[tokio::test]
async fn there_is_nothing_to_upgrade() {
    let fixture = fixture();
    let check = as_admin(&fixture, (Method::GET, "_upgrade_check"), None).await;
    check.assert_json(&json!({"status": "OK", "upgradeAvailable": false}));
    let perform = as_admin(&fixture, (Method::POST, "_upgrade_perform"), None).await;
    assert_eq!(perform.status_code(), StatusCode::BAD_REQUEST);
    perform.assert_json(&json!({
        "status": "BAD_REQUEST",
        "message": "Unable to upgrade, no differences found in 'roles' config",
    }));
}

#[rstest]
#[case::token(Method::POST, "internalusers/reader/authtoken")]
#[case::users(Method::GET, "user")]
#[case::check(Method::GET, "_upgrade_check")]
#[case::perform(Method::POST, "_upgrade_perform")]
#[tokio::test]
async fn others_may_not(#[case] method: Method, #[case] path: &str) {
    let refused = ask(&fixture(), ("reader", PASSWORD), (method, path), None).await;
    refused.assert_json(&json!({
        "status": "FORBIDDEN",
        "message": "No permission to access REST API: User reader with Security roles [logs_reader] does not have any role privileged for admin access",
    }));
}

#[rstest]
#[case::a_user(Method::PATCH, "user/kk", "DELETE, GET, PUT")]
#[case::users(Method::PATCH, "user", "GET")]
#[case::a_token(Method::GET, "internalusers/kk/authtoken", "POST")]
#[case::check(Method::POST, "_upgrade_check", "GET")]
#[case::perform(Method::GET, "_upgrade_perform", "POST")]
#[tokio::test]
async fn other_methods_are_refused(
    #[case] method: Method,
    #[case] path: &str,
    #[case] allowed: &str,
) {
    let refused = as_admin(&fixture(), (method.clone(), path), None).await;
    assert_eq!(refused.status_code(), StatusCode::METHOD_NOT_ALLOWED);
    let expected = format!(
        "Incorrect HTTP method for uri [{API}/{path}] and method [{method}], allowed: [{allowed}]"
    );
    assert_eq!(reason(&refused), expected);
}
