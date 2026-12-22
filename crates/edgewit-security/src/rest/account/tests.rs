//! The account API: one's own account and password.

use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use super::{change_password, get};
use crate::{
    Security, Subject,
    fixtures::{HASH, PASSWORD, config},
    model::SecurityConfig,
    password::{Policy, verify},
};

fn base() -> SecurityConfig {
    config(
        &format!(
            "kirk:\n  hash: \"{HASH}\"\n  backend_roles: [captain]\n  attributes: {{ship: enterprise}}\nadmin:\n  hash: \"{HASH}\"\n  reserved: true\n"
        ),
        "",
        "readall:\n  backend_roles: [captain]\n",
        "",
    )
}

fn subject(name: &str) -> Arc<Subject> {
    Security::new(base(), Policy::default())
        .authenticate(name, PASSWORD, None)
        .expect("authenticated")
}

#[test]
fn the_account_shows_the_user_and_its_roles() {
    let reply = get(&base(), &subject("kirk"), Some("__user__"));

    assert_eq!(
        reply.body,
        json!({
            "user_name": "kirk",
            "is_reserved": false,
            "is_hidden": false,
            "is_internal_user": true,
            "user_requested_tenant": "__user__",
            "backend_roles": ["captain"],
            "custom_attribute_names": ["attr.internal.ship"],
            "tenants": {"kirk": true},
            "roles": ["readall"],
        })
    );
}

#[test]
fn the_right_current_password_changes_the_password() {
    let body = json!({"current_password": PASSWORD, "password": "Correct-Horse-Battery-9"});

    let (config, reply) =
        change_password(&base(), &subject("kirk"), &body, Policy::default()).expect("changed");

    assert_eq!(reply.status, 200);
    assert!(verify(
        "Correct-Horse-Battery-9",
        &config.internal_users["kirk"].hash
    ));
}

#[rstest]
#[case::wrong_current(json!({"current_password": "wrong", "password": "Correct-Horse-Battery-9"}), "kirk", 400)]
#[case::no_current(json!({"password": "Correct-Horse-Battery-9"}), "kirk", 400)]
#[case::weak(json!({"current_password": PASSWORD, "password": "password"}), "kirk", 400)]
#[case::nothing_new(json!({"current_password": PASSWORD}), "kirk", 400)]
#[case::reserved(json!({"current_password": PASSWORD, "password": "Correct-Horse-Battery-9"}), "admin", 403)]
fn a_password_change_is_refused(#[case] body: Value, #[case] user: &str, #[case] status: u16) {
    let reply =
        change_password(&base(), &subject(user), &body, Policy::default()).expect_err("refused");

    assert_eq!(reply.status, status);
}
