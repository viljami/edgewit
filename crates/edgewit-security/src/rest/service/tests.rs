use rstest::rstest;
use serde_json::{Value, json};

use super::{filter, token};
use crate::{
    fixtures::{HASH, config},
    model::{Kind, SecurityConfig},
    password::{Policy, verify},
    rest::{Caller, Changed, Reply, get, patch, put},
};

const USER: Caller = Caller { admin: false };

fn base() -> SecurityConfig {
    let user = |name: &str, more: &str| format!("{name}:\n  hash: \"{HASH}\"\n{more}");
    let users = [
        user("kirk", ""),
        user(
            "probe",
            "  attributes: {service: 'TRUE', enabled: 'True'}\n",
        ),
        user("off", "  attributes: {service: 'true', enabled: 'false'}\n"),
        user("unsaid", "  attributes: {service: 'true'}\n"),
        user(
            "nobody",
            "  attributes: {service: 'false', enabled: 'true'}\n",
        ),
        user(
            "ours",
            "  reserved: true\n  attributes: {service: 'true', enabled: 'true'}\n",
        ),
    ];
    config(&users.concat(), "", "", "")
}

fn said(reply: &Reply) -> (u16, &str) {
    (reply.status, reply.body["message"].as_str().unwrap_or("?"))
}

fn save(name: &str, body: &Value) -> Changed {
    let policy = Policy::default();
    put(&base(), Kind::InternalUsers, Some(name), body, USER, policy)
}

#[test]
fn a_token_is_a_new_password() {
    let (config, reply) = token(&base(), "probe", USER).expect("a token");

    let (status, message) = said(&reply);
    let start = "'probe' authtoken generated Basic auth token with user=probe, password=";
    let password = message.strip_prefix(start).expect(message);
    assert_eq!((status, password.len()), (200, 32));
    assert!(password.chars().all(|c| c.is_ascii_alphanumeric()));
    assert!(verify(password, &config.internal_users["probe"].hash));
    let (_, other) = token(&config, "probe", USER).expect("another token");
    assert_ne!(other, reply);
}

const NO_TOKEN: &str = "An auth token could not be generated for the specified account.";

#[rstest]
#[case::nobody("x", 404, "user 'x' not found.")]
#[case::a_person("kirk", 400, NO_TOKEN)]
#[case::said_to_be_none("nobody", 400, NO_TOKEN)]
#[case::disabled("off", 400, NO_TOKEN)]
#[case::not_enabled("unsaid", 400, NO_TOKEN)]
#[case::reserved("ours", 403, "Resource 'ours' is reserved.")]
fn no_token_is_given(#[case] name: &str, #[case] status: u16, #[case] message: &str) {
    let refused = token(&base(), name, USER).expect_err("refused");

    assert_eq!(said(&refused), (status, message));
}

#[rstest]
#[case::services("service", &["off", "ours", "probe", "unsaid"])]
#[case::in_capitals("SERVICE", &["off", "ours", "probe", "unsaid"])]
#[case::others("internal", &["kirk", "nobody"])]
#[case::all("any", &["kirk", "nobody", "off", "ours", "probe", "unsaid"])]
fn users_are_filtered(#[case] by: &str, #[case] expected: &[&str]) {
    let mut users = get(&base(), Kind::InternalUsers, None, USER).body;
    filter(&mut users, by);

    let names: Vec<&String> = users.as_object().expect("users").keys().collect();
    assert_eq!(names, expected);
}

#[rstest]
#[case::new("new", 201)]
#[case::of_a_person("kirk", 200)]
#[case::again("probe", 200)]
fn a_service_account_is_saved_without_a_password(#[case] name: &str, #[case] status: u16) {
    let body = json!({"attributes": {"service": "true"}, "password": "", "hash": ""});
    let (config, reply) = save(name, &body).expect("saved");

    assert_eq!(reply.status, status);
    let hash = &config.internal_users[name].hash;
    assert!(hash != HASH && !hash.is_empty(), "{hash}");
}

#[rstest]
#[case::password(
    json!({"password": "changeme-Correct-Horse-7"}),
    "A password cannot be provided for a service account. Failed to register service account: probe"
)]
#[case::hash(
    json!({"hash": HASH.replace("$2b$", "$2a$")}),
    "A password hash cannot be provided for service account. Failed to register service account: probe"
)]
fn a_service_account_has_no_known_password(#[case] mut body: Value, #[case] message: &str) {
    body["attributes"] = json!({"service": "true", "enabled": "true"});
    let refused = save("probe", &body).expect_err("refused");

    assert_eq!(said(&refused), (400, message));
}

#[test]
fn a_patch_keeps_the_token() {
    let body = json!([{"op": "add", "path": "/backend_roles", "value": ["crew"]}]);
    let (kind, policy) = (Kind::InternalUsers, Policy::default());
    let (config, _) = patch(&base(), kind, Some("probe"), &body, USER, policy).expect("patched");

    let probe = &config.internal_users["probe"];
    assert_eq!(probe.backend_roles, ["crew"]);
    assert_eq!(probe.hash, HASH);
}
