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
fn disabled_security_is_never_refused() {
    assert_eq!(check(&Security::default(), true, true, false), None);
}

#[rstest]
#[case::files_without_dir(
    enabled(Source::Files, None),
    false,
    false,
    false,
    "security.config_dir"
)]
#[case::with_the_token(enabled(Source::Api, None), true, false, false, "auth.enabled")]
#[case::api_in_a_cluster(enabled(Source::Api, None), false, true, true, "security.source")]
#[case::cluster_without_mutual_tls(
    enabled(Source::Files, Some("/etc/edgewit/security")),
    false,
    true,
    false,
    "security.enabled"
)]
fn conflicting_settings_are_refused(
    #[case] security: Security,
    #[case] auth: bool,
    #[case] clustered: bool,
    #[case] transport_tls: bool,
    #[case] key: &str,
) {
    let (refused, _) = check(&security, auth, clustered, transport_tls).expect("refused");

    assert_eq!(refused, key);
}

#[rstest]
#[case::single_node_api(enabled(Source::Api, None), false)]
#[case::cluster_files_with_tls(enabled(Source::Files, Some("/etc/edgewit/security")), true)]
fn workable_settings_pass(#[case] security: Security, #[case] clustered: bool) {
    assert_eq!(check(&security, false, clustered, true), None);
}
