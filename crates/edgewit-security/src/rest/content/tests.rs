//! Checking bodies of the security REST API.

use rstest::rstest;
use serde_json::{Value, json};

use super::{Context, entry};
use crate::{
    fixtures::{HASH, config},
    model::{Kind, SecurityConfig},
    password::{Policy, verify},
    rest::Reply,
};

fn base() -> SecurityConfig {
    config(
        "",
        "secret_role:\n  hidden: true\nrest_admin:\n  cluster_permissions: [\"restapi:admin/roles\"]\n",
        "",
        "",
    )
}

fn check(
    kind: Kind,
    name: &str,
    body: &Value,
    admin: bool,
    existing: Option<&Value>,
) -> Result<Value, Reply> {
    let config = base();
    entry(
        &Context {
            kind,
            name,
            admin,
            config: &config,
            existing,
            policy: Policy::default(),
        },
        body,
    )
}

fn reason(reply: &Reply) -> &str {
    reply.body["reason"]
        .as_str()
        .or_else(|| reply.body["message"].as_str())
        .unwrap_or_default()
}

#[test]
fn a_new_users_password_is_hashed_and_never_kept() {
    let stored = check(
        Kind::InternalUsers,
        "kirk",
        &json!({"password": "Correct-Horse-Battery-9", "backend_roles": ["captain"]}),
        false,
        None,
    )
    .expect("valid");

    assert!(stored.get("password").is_none());
    assert!(verify(
        "Correct-Horse-Battery-9",
        stored["hash"].as_str().expect("hash")
    ));
    assert_eq!(stored["backend_roles"], json!(["captain"]));
    assert_eq!(stored["reserved"], json!(false));
}

#[test]
fn an_existing_user_keeps_its_hash_without_a_new_password() {
    let existing = json!({"hash": HASH});

    let stored = check(
        Kind::InternalUsers,
        "kirk",
        &json!({"description": "d"}),
        false,
        Some(&existing),
    )
    .expect("valid");

    assert_eq!(stored["hash"], json!(HASH));
}

#[rstest]
#[case::no_password(json!({}), 400, "Please specify either 'hash' or 'password' when creating a new internal user.")]
#[case::weak(json!({"password": "password"}), 400, "Weak password")]
#[case::not_bcrypt(json!({"hash": "plain"}), 400, "hash is not a bcrypt hash ($2a$, $2b$ or $2y$): Edgewit checks only bcrypt")]
#[case::unknown_key(json!({"password": "Correct-Horse-Battery-9", "admin": true}), 400, "Invalid configuration")]
#[case::reserved_needs_admin(json!({"password": "Correct-Horse-Battery-9", "reserved": true}), 400, "Invalid configuration")]
#[case::wrong_type(json!({"password": "Correct-Horse-Battery-9", "backend_roles": "captain"}), 400, "Wrong datatype")]
#[case::null_item(json!({"password": "Correct-Horse-Battery-9", "backend_roles": [null]}), 400, "`null` or blank values are not allowed as json array elements")]
#[case::missing_role(json!({"password": "Correct-Horse-Battery-9", "opendistro_security_roles": ["nope"]}), 404, "role 'nope' not found.")]
#[case::hidden_role(json!({"password": "Correct-Horse-Battery-9", "opendistro_security_roles": ["secret_role"]}), 404, "Resource 'secret_role' is not available.")]
#[case::not_an_object(json!([]), 400, "Could not parse content of request.")]
fn bad_user_bodies_are_refused(#[case] body: Value, #[case] status: u16, #[case] message: &str) {
    let reply = check(Kind::InternalUsers, "kirk", &body, false, None).expect_err("refused");

    assert_eq!(reply.status, status);
    assert_eq!(reason(&reply), message);
}

#[test]
fn invalid_keys_and_wrong_types_name_the_key() {
    let invalid = check(
        Kind::RolesMapping,
        "readall",
        &json!({"user": ["x"]}),
        false,
        None,
    )
    .expect_err("refused");
    let wrong = check(
        Kind::RolesMapping,
        "readall",
        &json!({"users": "x"}),
        false,
        None,
    )
    .expect_err("refused");

    assert_eq!(invalid.body["invalid_keys"], json!({"keys": "user"}));
    assert_eq!(wrong.body["users"], json!("Array expected"));
}

#[rstest]
#[case::colon("kirk:1")]
#[case::star("kirk*")]
#[case::question("kirk?")]
#[case::regex("/kirk/")]
fn a_user_name_that_reads_as_a_pattern_is_refused(#[case] name: &str) {
    let reply = check(
        Kind::InternalUsers,
        name,
        &json!({"password": "Correct-Horse-Battery-9"}),
        false,
        None,
    )
    .expect_err("refused");

    assert_eq!(reply.status, 400);
}

#[test]
fn an_admin_may_set_reserved_and_hidden() {
    let stored = check(
        Kind::Roles,
        "ops",
        &json!({"reserved": true, "hidden": true, "cluster_permissions": ["cluster_monitor"]}),
        true,
        None,
    )
    .expect("valid");

    assert_eq!(stored["reserved"], json!(true));
    assert_eq!(stored["hidden"], json!(true));
}

#[rstest]
#[case::dls(json!({"index_permissions": [{"index_patterns": ["*"], "dls": "not json", "allowed_actions": ["read"]}]}), 400)]
#[case::rest_admin(json!({"cluster_permissions": ["restapi:admin/internalusers"]}), 403)]
fn roles_without_dls_or_rest_admin_permissions(#[case] body: Value, #[case] status: u16) {
    let reply = check(Kind::Roles, "ops", &body, true, None).expect_err("refused");

    assert_eq!(reply.status, status);
}

#[rstest]
#[case::missing_role("nope", 404, "role 'nope' not found.")]
#[case::rest_admin_role("rest_admin", 403, "Access denied")]
fn a_mapping_needs_a_role_it_may_map(
    #[case] role: &str,
    #[case] status: u16,
    #[case] message: &str,
) {
    let reply = check(
        Kind::RolesMapping,
        role,
        &json!({"users": ["kirk"]}),
        false,
        None,
    )
    .expect_err("refused");

    assert_eq!((reply.status, reason(&reply)), (status, message));
}

#[rstest]
#[case::role_name(
    "readall",
    "readall is an existing role. A action group cannot be named with an existing role name."
)]
#[case::itself("mine", "mine cannot be an allowed_action of itself")]
fn action_group_rules(#[case] name: &str, #[case] message: &str) {
    let reply = check(
        Kind::ActionGroups,
        name,
        &json!({"allowed_actions": ["mine", "read"]}),
        false,
        None,
    )
    .expect_err("refused");

    assert_eq!(reason(&reply), message);
}

#[test]
fn an_action_group_type_must_be_cluster_or_index() {
    let reply = check(
        Kind::ActionGroups,
        "mine",
        &json!({"allowed_actions": ["read"], "type": "kibana"}),
        false,
        None,
    )
    .expect_err("refused");

    assert_eq!(
        reason(&reply),
        "Invalid action group type: kibana. Supported types are: cluster, index."
    );
}
