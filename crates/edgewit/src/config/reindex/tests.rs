//! `reindex.*`: from variables, by OpenSearch's names too, and what is refused.

use rstest::rstest;

use crate::config::{Config, ConfigError, load};

fn from_env(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
    let env = [("EDGEWIT_DATA_DIR", "/data")]
        .into_iter()
        .chain(vars.iter().copied())
        .map(|(name, value)| (name.to_owned(), value.to_owned()));
    load(Vec::new(), env)
}

#[test]
fn no_remote_is_allowed_by_default() {
    let config = from_env(&[]).expect("a valid config");
    assert!(config.reindex.remote.allowlist.is_empty());
}

#[rstest]
#[case::edgewit(
    "EDGEWIT_REINDEX__REMOTE__ALLOWLIST",
    "EDGEWIT_REINDEX__SSL__CERTIFICATE_AUTHORITIES"
)]
#[case::opensearch("reindex.remote.allowlist", "reindex.ssl.certificate_authorities")]
fn the_lists_come_from_variables(#[case] allowlist: &str, #[case] authorities: &str) {
    let config = from_env(&[
        (allowlist, "a.example:9200,10.0.0.*:*"),
        (authorities, "/ca/one.pem,/ca/two.pem"),
    ])
    .expect("a valid config");
    assert_eq!(
        config.reindex.remote.allowlist,
        ["a.example:9200", "10.0.0.*:*"]
    );
    let authorities = &config.reindex.ssl.certificate_authorities;
    assert_eq!(authorities.len(), 2);
    assert_eq!(authorities[1].to_str(), Some("/ca/two.pem"));
}

#[rstest]
#[case::star("*")]
#[case::star_and_port("*:*")]
#[case::among_others("a.example:9200,*:*")]
fn a_list_that_allows_every_address_is_refused(#[case] allowlist: &str) {
    let error = from_env(&[("reindex.remote.allowlist", allowlist)])
        .expect_err("refused")
        .to_string();
    assert!(error.contains("reindex.remote.allowlist"), "{error}");
}
