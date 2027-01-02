//! `security.*` against the rest of the configuration.

use std::path::PathBuf;

use rstest::rstest;

use super::{Security, Source, check};
use crate::config::tests::load_env;

fn enabled(source: Source, config_dir: Option<&str>) -> Security {
    Security {
        enabled: true,
        source,
        config_dir: config_dir.map(PathBuf::from),
        ..Security::default()
    }
}

#[test]
fn security_is_on_by_default_and_disabled_security_is_never_refused() {
    assert!(Security::default().enabled);
    let disabled = Security {
        enabled: false,
        ..Security::default()
    };
    assert_eq!(check(&disabled, true, false), None);
}

#[rstest]
#[case::files_without_dir(enabled(Source::Files, None), false, false, "security.config_dir")]
#[case::cluster_without_mutual_tls(
    enabled(Source::Files, Some("/etc/edgewit/security")),
    true,
    false,
    "security.enabled"
)]
fn conflicting_settings_are_refused(
    #[case] security: Security,
    #[case] clustered: bool,
    #[case] transport_tls: bool,
    #[case] key: &str,
) {
    let (refused, _) = check(&security, clustered, transport_tls).expect("refused");

    assert_eq!(refused, key);
}

#[rstest]
#[case::single_node_api(enabled(Source::Api, None), false)]
#[case::cluster_api_with_tls(enabled(Source::Api, None), true)]
#[case::cluster_files_with_tls(enabled(Source::Files, Some("/etc/edgewit/security")), true)]
fn workable_settings_pass(#[case] security: Security, #[case] clustered: bool) {
    assert_eq!(check(&security, clustered, true), None);
}

fn masking(salt: Option<&str>, algorithm: Option<&str>) -> Security {
    Security {
        compliance: super::Compliance {
            salt: salt.map(|salt| super::Secret(salt.to_owned())),
            immutable_indices: Vec::new(),
        },
        masked_fields: super::MaskedFields {
            algorithm: algorithm.map(str::to_owned),
        },
        ..Security::default()
    }
}

#[rstest]
#[case::short_salt(
    masking(Some("changeme"), None),
    "security.compliance.salt",
    "the compliance salt must contain at least 16 bytes"
)]
#[case::unknown_algorithm(
    masking(None, Some("NOPE")),
    "security.masked_fields.algorithm",
    "Invalid algorithm NOPE"
)]
fn masking_settings_that_cannot_hash_are_refused(
    #[case] security: Security,
    #[case] key: &str,
    #[case] reason: &str,
) {
    assert_eq!(
        check(&security, false, false),
        Some((key, reason.to_owned()))
    );
}

#[rstest]
#[case::defaults(masking(None, None))]
#[case::own_salt_and_algorithm(masking(Some("changeme-changeme"), Some("SHA-256")))]
#[case::legacy(masking(None, Some("BLAKE2B_LEGACY_DEFAULT")))]
fn masking_settings_that_can_hash_are_accepted(#[case] security: Security) {
    assert_eq!(check(&security, false, false), None);
}

#[test]
fn dashboards_tenants_are_set_from_the_environment() {
    let config = load_env(&[
        ("EDGEWIT_DATA_DIR", "/tmp/x"),
        (
            "EDGEWIT_SECURITY__DASHBOARDS__MULTITENANCY_ENABLED",
            "false",
        ),
        (
            "EDGEWIT_SECURITY__DASHBOARDS__PRIVATE_TENANT_ENABLED",
            "false",
        ),
        ("EDGEWIT_SECURITY__DASHBOARDS__DEFAULT_TENANT", "ops"),
        ("EDGEWIT_SECURITY__DASHBOARDS__INDEX", ".dashboards"),
        (
            "EDGEWIT_SECURITY__DASHBOARDS__SERVER_USERNAME",
            "dashboards",
        ),
    ])
    .expect("every security.dashboards key has a variable");

    let dashboards = config.security.dashboards;
    assert!(!dashboards.multitenancy_enabled);
    assert!(!dashboards.private_tenant_enabled);
    assert_eq!(dashboards.default_tenant, "ops");
    assert_eq!(dashboards.index, ".dashboards");
    assert_eq!(dashboards.server_username, "dashboards");
}

#[rstest]
#[case::edgewit(&[
    ("EDGEWIT_SECURITY__KERBEROS__ACCEPTOR_PRINCIPAL", "HTTP/a, HTTP/b"),
    ("EDGEWIT_SECURITY__KERBEROS__ACCEPTOR_KEYTAB_FILEPATH", "/http.keytab"),
])]
#[case::opensearch(&[
    ("plugins.security.kerberos.acceptor_principal", "HTTP/a, HTTP/b"),
    ("plugins.security.kerberos.acceptor_keytab_filepath", "/http.keytab"),
])]
fn the_service_in_kerberos_comes_from_the_environment(#[case] vars: &[(&str, &str)]) {
    let vars = [&[("EDGEWIT_DATA_DIR", "/d")], vars].concat();
    let kerberos = load_env(&vars).expect("settings").security.kerberos;
    assert_eq!(kerberos.acceptor_principal, ["HTTP/a", "HTTP/b"]);
    let file = kerberos.acceptor_keytab_filepath;
    assert_eq!(file, Some(PathBuf::from("/http.keytab")));
}

#[rstest]
#[case::edgewit(&[
    ("EDGEWIT_SECURITY__NODES_DN", "CN=a,O=X; CN=*.b"),
    ("EDGEWIT_SECURITY__NODES_DN_DYNAMIC_CONFIG_ENABLED", "true"),
])]
#[case::opensearch(&[
    ("plugins.security.nodes_dn", "CN=a,O=X; CN=*.b"),
    ("plugins.security.nodes_dn_dynamic_config_enabled", "true"),
])]
fn the_nodes_that_may_join_come_from_the_environment(#[case] vars: &[(&str, &str)]) {
    let vars = [&[("EDGEWIT_DATA_DIR", "/d")], vars].concat();
    let security = load_env(&vars).expect("settings").security;
    assert_eq!(security.nodes_dn, ["CN=a,O=X", "CN=*.b"]);
    assert!(security.nodes_dn_dynamic_config_enabled);
}

#[rstest]
#[case("EDGEWIT_SECURITY__NODES_DN", "CN=a")]
#[case("EDGEWIT_SECURITY__NODES_DN_DYNAMIC_CONFIG_ENABLED", "true")]
fn names_of_nodes_without_security_are_refused(#[case] name: &str, #[case] value: &str) {
    let vars = [
        ("EDGEWIT_DATA_DIR", "/d"),
        ("EDGEWIT_SECURITY__ENABLED", "false"),
        (name, value),
    ];
    let refused = load_env(&vars).unwrap_err().to_string();
    assert!(refused.contains("needs security.enabled"), "{refused}");
}
