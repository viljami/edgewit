//! The security REST API's operations on users, roles, mappings and action groups.

use serde_json::{Value, json};

use super::{Caller, Reply, delete, get, patch, put};
use crate::{
    fixtures::{HASH, config},
    model::{Kind, SecurityConfig},
    password::Policy,
};

const USER: Caller = Caller { admin: false };
const ADMIN: Caller = Caller { admin: true };

fn base() -> SecurityConfig {
    config(
        &format!(
            "kirk:\n  hash: \"{HASH}\"\n  backend_roles: [captain]\nadmin:\n  hash: \"{HASH}\"\n  reserved: true\nghost:\n  hash: \"{HASH}\"\n  hidden: true\n"
        ),
        "",
        "readall:\n  backend_roles: [captain]\n",
        "",
    )
}

fn message(reply: &Reply) -> (u16, &str) {
    (
        reply.status,
        reply.body["message"].as_str().unwrap_or_default(),
    )
}

#[test]
fn get_shows_every_visible_entry_without_hashes() {
    let reply = get(&base(), Kind::InternalUsers, None, USER);

    assert_eq!(reply.status, 200);
    let users: Vec<&String> = reply.body.as_object().expect("object").keys().collect();
    assert_eq!(users, ["admin", "kirk"]);
    assert_eq!(reply.body["kirk"]["hash"], json!(""));
    assert_eq!(reply.body["kirk"]["backend_roles"], json!(["captain"]));
}

#[test]
fn an_admin_sees_hidden_entries() {
    let reply = get(&base(), Kind::InternalUsers, Some("ghost"), ADMIN);

    assert_eq!(reply.status, 200);
    assert_eq!(reply.body["ghost"]["hidden"], json!(true));
}

#[test]
fn get_one_answers_404_for_missing_and_hidden_entries() {
    let missing = get(&base(), Kind::InternalUsers, Some("nobody"), USER);
    let hidden = get(&base(), Kind::InternalUsers, Some("ghost"), USER);

    assert_eq!(message(&missing), (404, "user 'nobody' not found."));
    assert_eq!(
        message(&hidden),
        (404, "Resource 'ghost' is not available.")
    );
    assert_eq!(missing.body["status"], json!("NOT_FOUND"));
}

#[test]
fn built_in_roles_are_listed_as_static() {
    let reply = get(&base(), Kind::Roles, Some("readall"), USER);

    assert_eq!(reply.body["readall"]["static"], json!(true));
    assert_eq!(reply.body["readall"]["reserved"], json!(true));
}

#[test]
fn put_creates_then_updates() {
    let body = json!({"password": "Correct-Horse-Battery-9"});

    let (config, created) = put(
        &base(),
        Kind::InternalUsers,
        Some("spock"),
        &body,
        USER,
        Policy::default(),
    )
    .expect("created");
    let (_, updated) = put(
        &config,
        Kind::InternalUsers,
        Some("spock"),
        &json!({}),
        USER,
        Policy::default(),
    )
    .expect("updated");

    assert_eq!(message(&created), (201, "'spock' created."));
    assert_eq!(created.body["status"], json!("CREATED"));
    assert_eq!(message(&updated), (200, "'spock' updated."));
}

#[test]
fn reserved_and_static_entries_are_protected() {
    let body = json!({"password": "Correct-Horse-Battery-9"});

    let reserved = put(
        &base(),
        Kind::InternalUsers,
        Some("admin"),
        &body,
        USER,
        Policy::default(),
    )
    .expect_err("refused");
    let hidden = delete(&base(), Kind::InternalUsers, Some("ghost"), USER).expect_err("refused");
    let built_in = delete(&base(), Kind::Roles, Some("readall"), ADMIN).expect_err("refused");

    assert_eq!(message(&reserved), (403, "Resource 'admin' is reserved."));
    assert_eq!(
        message(&hidden),
        (404, "Resource 'ghost' is not available.")
    );
    assert_eq!(message(&built_in), (403, "Resource 'readall' is static."));
    assert!(
        put(
            &base(),
            Kind::InternalUsers,
            Some("admin"),
            &body,
            ADMIN,
            Policy::default()
        )
        .is_ok()
    );
}

#[test]
fn delete_removes_and_needs_a_name() {
    let (config, reply) =
        delete(&base(), Kind::InternalUsers, Some("kirk"), USER).expect("deleted");

    assert_eq!(message(&reply), (200, "'kirk' deleted."));
    assert!(!config.internal_users.contains_key("kirk"));
    let missing = delete(&base(), Kind::RolesMapping, None, USER).expect_err("refused");
    assert_eq!(message(&missing), (400, "No rolesmapping specified."));
}

#[test]
fn patch_one_entry() {
    let ops = json!([{"op": "replace", "path": "/backend_roles", "value": ["commander"]}]);

    let (config, reply) = patch(
        &base(),
        Kind::InternalUsers,
        Some("kirk"),
        &ops,
        USER,
        Policy::default(),
    )
    .expect("patched");

    assert_eq!(message(&reply), (200, "'kirk' updated."));
    assert_eq!(config.internal_users["kirk"].backend_roles, ["commander"]);
    assert_eq!(config.internal_users["kirk"].hash, HASH);
}

#[test]
fn patch_the_whole_kind_adds_and_removes_entries() {
    let ops = json!([
        {"op": "add", "path": "/spock", "value": {"password": "Correct-Horse-Battery-9", "backend_roles": ["science"]}},
        {"op": "remove", "path": "/kirk"}
    ]);

    let (config, reply) = patch(
        &base(),
        Kind::InternalUsers,
        None,
        &ops,
        USER,
        Policy::default(),
    )
    .expect("patched");

    assert_eq!(message(&reply), (200, "Resource updated."));
    assert!(config.internal_users.contains_key("spock"));
    assert!(!config.internal_users.contains_key("kirk"));
    // Untouched entries keep their flags.
    assert!(config.internal_users["admin"].reserved);
    assert!(config.internal_users["ghost"].hidden);
}

#[test]
fn a_patch_that_changes_nothing_says_so() {
    let ops = json!([{"op": "replace", "path": "/kirk/backend_roles", "value": ["captain"]}]);

    let reply = patch(
        &base(),
        Kind::InternalUsers,
        None,
        &ops,
        USER,
        Policy::default(),
    )
    .expect_err("no change");

    assert_eq!(message(&reply), (200, "No updates required"));
}

#[test]
fn a_patch_cannot_touch_a_reserved_entry_or_set_flags() {
    let reserved = json!([{"op": "remove", "path": "/admin"}]);
    let flag = json!([{"op": "add", "path": "/reserved", "value": true}]);

    let on_reserved = patch(
        &base(),
        Kind::InternalUsers,
        None,
        &reserved,
        USER,
        Policy::default(),
    )
    .expect_err("refused");
    let setting_flag = patch(
        &base(),
        Kind::InternalUsers,
        Some("kirk"),
        &flag,
        USER,
        Policy::default(),
    )
    .expect_err("refused");

    assert_eq!(
        message(&on_reserved),
        (403, "Resource 'admin' is reserved.")
    );
    assert_eq!(setting_flag.body["reason"], json!("Invalid configuration"));
}

#[test]
fn a_patch_with_an_unsupported_operation_is_a_400() {
    let ops: Value = json!([{"op": "copy", "from": "/kirk", "path": "/kirk2"}]);

    let reply = patch(
        &base(),
        Kind::InternalUsers,
        None,
        &ops,
        USER,
        Policy::default(),
    )
    .expect_err("refused");

    assert_eq!(reply.status, 400);
}
