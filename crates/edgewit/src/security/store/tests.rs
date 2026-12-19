//! Seeding, storing and reloading the security configuration. Every password here is fake.

use std::{fs, os::unix::fs::PermissionsExt};

use rstest::rstest;

use super::{DIR, load};
use crate::config::security::{Security, Source};

/// Strong enough for the default policy, and obviously fake.
const ADMIN_PASSWORD: &str = "changeme-Correct-Horse-7";

const ROLES: &str =
    "_meta:\n  type: roles\n  config_version: 2\nreader:\n  cluster_permissions: []\n";

fn settings() -> Security {
    Security {
        enabled: true,
        ..Security::default()
    }
}

#[test]
fn the_initial_admin_password_creates_an_admin_mapped_to_all_access() {
    let data_dir = tempfile::tempdir().expect("data dir");

    let (config, store) = load(&settings(), data_dir.path(), Some(ADMIN_PASSWORD)).expect("load");

    let admin = &config.internal_users["admin"];
    assert!(edgewit_security::password::verify(
        ADMIN_PASSWORD,
        &admin.hash
    ));
    assert!(!admin.reserved);
    assert_eq!(config.roles_mapping["all_access"].backend_roles, ["admin"]);
    assert!(store.is_writable());
}

#[test]
fn the_stored_configuration_wins_over_the_files_and_hides_its_hashes() {
    let data_dir = tempfile::tempdir().expect("data dir");
    let config_dir = tempfile::tempdir().expect("config dir");
    let mut settings = settings();
    load(&settings, data_dir.path(), Some(ADMIN_PASSWORD)).expect("seed");
    fs::write(config_dir.path().join("roles.yml"), ROLES).expect("roles");
    settings.config_dir = Some(config_dir.path().to_owned());

    let (config, _) = load(&settings, data_dir.path(), None).expect("reload");

    assert!(config.internal_users.contains_key("admin"));
    assert!(!config.roles.contains_key("reader"));
    let mode = fs::metadata(data_dir.path().join(DIR))
        .expect("store dir")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn the_files_source_reads_the_files_and_stores_nothing() {
    let data_dir = tempfile::tempdir().expect("data dir");
    let config_dir = tempfile::tempdir().expect("config dir");
    let users = "_meta:\n  type: internalusers\n  config_version: 2\nreader:\n  hash: $2b$04$kvQPRrRp1LwUqzrRiFrPM.sKVcgLzfN4eU9FDAxiVI6CkPnOvOefS\n";
    fs::write(config_dir.path().join("internal_users.yml"), users).expect("users");
    let settings = Security {
        source: Source::Files,
        config_dir: Some(config_dir.path().to_owned()),
        ..settings()
    };

    let (config, store) = load(&settings, data_dir.path(), Some(ADMIN_PASSWORD)).expect("load");

    assert_eq!(config.internal_users.keys().collect::<Vec<_>>(), ["reader"]);
    assert!(!store.is_writable());
    assert!(!data_dir.path().join(DIR).exists());
}

#[rstest]
#[case::no_user(
    None,
    "there is no internal user: add internal_users.yml to security.config_dir, or set OPENSEARCH_INITIAL_ADMIN_PASSWORD for the first start"
)]
#[case::weak_admin_password(
    Some("admin"),
    "EDGEWIT_INITIAL_ADMIN_PASSWORD (or OPENSEARCH_INITIAL_ADMIN_PASSWORD) is refused"
)]
fn a_configuration_nobody_can_use_is_refused(#[case] initial: Option<&str>, #[case] message: &str) {
    let data_dir = tempfile::tempdir().expect("data dir");

    let err = load(&settings(), data_dir.path(), initial).expect_err("refused");

    assert!(err.contains(message), "{err}");
}
