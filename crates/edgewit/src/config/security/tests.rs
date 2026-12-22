//! `security.*` against the rest of the configuration.

use std::path::PathBuf;

use rstest::rstest;

use super::{Security, Source, check};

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
#[case::api_in_a_cluster(enabled(Source::Api, None), true, true, "security.source")]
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
#[case::cluster_files_with_tls(enabled(Source::Files, Some("/etc/edgewit/security")), true)]
fn workable_settings_pass(#[case] security: Security, #[case] clustered: bool) {
    assert_eq!(check(&security, clustered, true), None);
}

fn masking(salt: Option<&str>, algorithm: Option<&str>) -> Security {
    Security {
        compliance: super::Compliance {
            salt: salt.map(|salt| super::Secret(salt.to_owned())),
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
