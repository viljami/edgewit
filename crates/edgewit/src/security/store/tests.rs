//! Seeding, storing and reloading the security configuration. Every password here is fake.

use std::{fs, os::unix::fs::PermissionsExt};

use rstest::rstest;

use super::{DIR, load, load_audit, load_nodes_dn};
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

const AUDIT_OFF: &str = "_meta:\n  type: audit\n  config_version: 2\nconfig:\n  enabled: false\n";

#[test]
fn audit_yml_seeds_the_stored_audit_configuration_once() {
    let data_dir = tempfile::tempdir().expect("data dir");
    let config_dir = tempfile::tempdir().expect("config dir");
    fs::write(config_dir.path().join("audit.yml"), AUDIT_OFF).expect("audit.yml");
    let mut settings = settings();
    settings.config_dir = Some(config_dir.path().to_owned());
    let (_, store) = load(&settings, data_dir.path(), Some(ADMIN_PASSWORD)).expect("seed");

    let seeded = load_audit(&settings, &store).expect("audit");
    fs::remove_file(config_dir.path().join("audit.yml")).expect("remove");
    let mut changed = seeded.clone();
    changed.audit.ignore_users = vec!["svc".to_owned()];
    store.save_audit(&changed).expect("save");
    let reloaded = load_audit(&settings, &store).expect("reload");

    assert!(!seeded.enabled);
    assert_eq!(reloaded, changed);
}

#[rstest]
#[case::files(false)]
#[case::api(true)]
fn without_audit_yml_the_shipped_audit_configuration_is_used(#[case] stored: bool) {
    let data_dir = tempfile::tempdir().expect("data dir");
    let config_dir = tempfile::tempdir().expect("config dir");
    let settings = Security {
        config_dir: Some(config_dir.path().to_owned()),
        ..settings()
    };
    let store = super::Store {
        dir: stored.then(|| data_dir.path().join(DIR)),
    };

    let audit = load_audit(&settings, &store).expect("audit");

    assert_eq!(audit, edgewit_security::audit::AuditConfig::default());
    assert_eq!(
        data_dir.path().join(DIR).join("audit.json").exists(),
        stored
    );
}

#[test]
fn an_invalid_audit_yml_stops_startup() {
    let config_dir = tempfile::tempdir().expect("config dir");
    fs::write(
        config_dir.path().join("audit.yml"),
        "config:\n  enabled: true\n",
    )
    .expect("audit.yml");
    let settings = Security {
        source: Source::Files,
        config_dir: Some(config_dir.path().to_owned()),
        ..settings()
    };
    let store = super::Store { dir: None };

    let err = load_audit(&settings, &store).unwrap_err();

    assert_eq!(
        err,
        "audit.yml has no _meta: start it with _meta: {type: \"audit\", config_version: 2}"
    );
}

#[test]
fn a_configuration_another_node_wrote_is_read_with_its_built_in_entries() {
    let data_dir = tempfile::tempdir().expect("data dir");
    let (mut config, store) =
        load(&settings(), data_dir.path(), Some(ADMIN_PASSWORD)).expect("seed");
    config.internal_users.remove("admin");
    let mut other = config.internal_users.clone();
    other.insert(
        "spock".to_owned(),
        edgewit_security::model::InternalUser {
            // The bcrypt hash of `test-password`, at the lowest cost.
            hash: "$2b$04$kvQPRrRp1LwUqzrRiFrPM.sKVcgLzfN4eU9FDAxiVI6CkPnOvOefS".to_owned(),
            ..edgewit_security::model::InternalUser::default()
        },
    );
    config.internal_users = other;
    let (file, _) = super::Store::FILES;
    let bytes = super::Store::config_bytes(&config).expect("bytes");
    store.write(file, &bytes).expect("write");

    let stored = store.stored().expect("read").expect("stored");

    assert!(stored.internal_users.contains_key("spock"));
    assert!(!stored.internal_users.contains_key("admin"));
    assert!(stored.roles.contains_key("all_access"));
}

#[test]
fn nothing_is_read_where_nothing_is_stored() {
    let data_dir = tempfile::tempdir().expect("data dir");
    let store = super::Store {
        dir: Some(data_dir.path().join(DIR)),
    };
    let files = super::Store { dir: None };

    assert_eq!(store.stored().expect("read").map(|_| ()), None);
    assert_eq!(store.stored_audit().expect("read"), None);
    assert_eq!(files.stored().expect("read").map(|_| ()), None);
}

#[test]
fn an_audit_configuration_another_node_wrote_is_read() {
    let data_dir = tempfile::tempdir().expect("data dir");
    let (_, store) = load(&settings(), data_dir.path(), Some(ADMIN_PASSWORD)).expect("seed");
    let mut config = load_audit(&settings(), &store).expect("audit");
    config.audit.ignore_users = vec!["svc".to_owned()];
    store.save_audit(&config).expect("save");

    assert_eq!(store.stored_audit().expect("read"), Some(config));
}

#[test]
fn every_shared_file_is_in_the_store() {
    let (config, audit) = super::Store::FILES;

    for file in [config, audit, "api_tokens.json"] {
        assert!(
            super::SHARED.contains(&format!("{DIR}/{file}").as_str()),
            "{file}"
        );
    }
}

/// The names of the nodes that may join are stored when the API keeps them, and only read when files do.
#[rstest]
#[case::by_the_api(Source::Api, true)]
#[case::by_files(Source::Files, false)]
fn the_nodes_that_may_join_are_stored_with_the_api(#[case] source: Source, #[case] stored: bool) {
    let data_dir = tempfile::tempdir().expect("data dir");
    let config_dir = tempfile::tempdir().expect("config dir");
    let yml = "_meta:\n  type: nodesdn\n  config_version: 2\nother:\n  nodes_dn: [\"CN=a\"]\n";
    fs::write(config_dir.path().join("nodes_dn.yml"), yml).expect("nodes_dn.yml");
    let settings = Security {
        source,
        nodes_dn_dynamic_config_enabled: true,
        config_dir: Some(config_dir.path().to_owned()),
        ..settings()
    };
    let found = load_nodes_dn(&settings, data_dir.path()).expect("load");
    assert_eq!(found["other"].nodes_dn, ["CN=a"]);
    let file = data_dir.path().join(DIR).join(super::NODES_DN_FILE);
    assert_eq!(file.exists(), stored);
}
