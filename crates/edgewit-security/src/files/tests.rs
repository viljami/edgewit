//! Reading the security plugin's YAML files.

use std::fs;

use rstest::rstest;

use super::{parse, read_dir};
use crate::{
    fixtures::HASH,
    model::{InternalUser, Kind, Role},
};

fn users(text: &str) -> Result<std::collections::BTreeMap<String, InternalUser>, String> {
    parse(Kind::InternalUsers, text).map_err(|err| err.0)
}

#[test]
fn an_opensearch_internal_users_file_reads_as_is() {
    let text = format!(
        r#"---
# The internal user database
_meta:
  type: "internalusers"
  config_version: 2
kirk:
  hash: "{HASH}"
  reserved: true
  backend_roles:
  - "captain"
  attributes:
    ship: "enterprise"
  description: "Demo user"
spock:
  hash: "{HASH}"
  opendistro_security_roles: ["readall"]
"#
    );

    let users = users(&text).expect("parse");

    assert_eq!(users.len(), 2);
    let kirk = &users["kirk"];
    assert!(kirk.reserved);
    assert_eq!(kirk.backend_roles, ["captain"]);
    assert_eq!(kirk.attributes["ship"], "enterprise");
    assert_eq!(kirk.description.as_deref(), Some("Demo user"));
    assert_eq!(users["spock"].opendistro_security_roles, ["readall"]);
}

#[test]
fn an_entry_without_fields_takes_the_defaults() {
    let roles = parse::<Role>(
        Kind::Roles,
        "_meta:\n  type: roles\n  config_version: 2\nempty:\n",
    )
    .expect("parse");

    assert_eq!(roles["empty"], Role::default());
}

#[rstest]
#[case::no_meta("kirk:\n  hash: x\n", "has no _meta")]
#[case::wrong_type(
    "_meta:\n  type: roles\n  config_version: 2\n",
    "_meta.type is \"roles\""
)]
#[case::old_version(
    "_meta:\n  type: internalusers\n  config_version: 1\n",
    "config_version must be 2"
)]
#[case::unknown_field(
    "_meta:\n  type: internalusers\n  config_version: 2\nkirk:\n  backend_role: [x]\n",
    "user [kirk]: unknown field `backend_role`"
)]
#[case::not_yaml("_meta: [", "not valid YAML")]
fn a_wrong_file_is_refused_with_its_name(#[case] text: &str, #[case] message: &str) {
    let err = users(text).expect_err("refused");

    assert!(err.starts_with("internal_users.yml"), "{err}");
    assert!(err.contains(message), "{err}");
}

#[test]
fn a_blank_file_has_no_entries() {
    assert!(users("# nothing here\n---\n").expect("parse").is_empty());
}

#[test]
fn a_directory_adds_the_built_in_roles_and_tolerates_missing_files() {
    let dir = tempfile::tempdir().expect("temp dir");
    fs::write(
        dir.path().join("internal_users.yml"),
        format!("_meta:\n  type: internalusers\n  config_version: 2\nkirk:\n  hash: \"{HASH}\"\n"),
    )
    .expect("write");

    let config = read_dir(dir.path()).expect("read");

    assert!(config.internal_users.contains_key("kirk"));
    assert!(config.roles["all_access"].is_static);
    assert!(config.action_groups["read"].is_static);
    assert!(config.roles_mapping.is_empty());
}

#[test]
fn a_directory_with_a_built_in_role_name_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    fs::write(
        dir.path().join("roles.yml"),
        "_meta:\n  type: roles\n  config_version: 2\nall_access:\n  cluster_permissions: [\"*\"]\n",
    )
    .expect("write");

    let err = read_dir(dir.path()).expect_err("refused");

    assert_eq!(
        err.0,
        "roles.yml: role [all_access] is built in and cannot be defined"
    );
}

/// What cannot be enforced is refused as the server starts, not passed over.
#[rstest]
#[case::a_user_without_a_hash(
    Kind::InternalUsers,
    "kirk:\n  backend_roles: [\"admin\"]\n",
    "internal_users.yml: user [kirk]: hash is missing: every internal user needs a bcrypt password hash"
)]
#[case::a_role_with_a_filter_that_is_none(
    Kind::Roles,
    "crew:\n  index_permissions:\n    - index_patterns: [\"logs\"]\n      dls: \"owner: kirk\"\n",
    "roles.yml: role [crew]: dls (document-level security) is not a JSON object: owner: kirk"
)]
fn a_directory_with_an_entry_that_cannot_be_enforced_is_refused(
    #[case] kind: Kind,
    #[case] entries: &str,
    #[case] message: &str,
) {
    let dir = tempfile::tempdir().expect("temp dir");
    let text = format!(
        "_meta:\n  type: {}\n  config_version: 2\n{entries}",
        kind.meta_type()
    );
    fs::write(dir.path().join(kind.file_name()), text).expect("write");

    let err = read_dir(dir.path()).expect_err("refused");

    assert_eq!(err.0, message);
}
