//! `forward.targets.*`: from variables and a file, and what is refused, without a value in the error.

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
fn a_target_comes_from_variables() {
    let config = from_env(&[
        (
            "EDGEWIT_FORWARD__TARGETS__CENTRAL__URL",
            "https://search.example:9200",
        ),
        ("EDGEWIT_FORWARD__TARGETS__CENTRAL__USERNAME", "edge"),
        ("EDGEWIT_FORWARD__TARGETS__CENTRAL__PASSWORD", "changeme"),
    ])
    .expect("a valid config");
    let target = &config.forward.targets["central"];
    assert_eq!(
        target.address(),
        Some((true, "search.example:9200".to_owned()))
    );
    assert_eq!(target.username.as_deref(), Some("edge"));
    assert!(!format!("{config:?}").contains("changeme"));
}

#[rstest]
#[case::https("https://a.example", Some((true, "a.example:443")))]
#[case::http("http://a.example/", Some((false, "a.example:80")))]
#[case::credentials("http://edge:changeme@a.example:9200", None)]
#[case::path("http://a.example:9200/search", None)]
#[case::other_scheme("ftp://a.example", None)]
#[case::no_scheme("a.example:9200", None)]
fn a_url_is_a_scheme_a_host_and_a_port(#[case] url: &str, #[case] address: Option<(bool, &str)>) {
    let target = super::Target {
        url: url.to_owned(),
        username: None,
        password: None,
        password_file: None,
        ca_file: None,
    };
    let address = address.map(|(https, address)| (https, address.to_owned()));
    assert_eq!(target.address(), address);
}

#[rstest]
#[case::credentials_in_the_url(
    &[("URL", "http://edge:changeme@a.example:9200")],
    "forward.targets.central.url (from EDGEWIT_FORWARD__TARGETS__CENTRAL__URL): must be http://<host>:<port> or \
     https://<host>:<port>, with no credentials, path or query"
)]
#[case::a_password_alone(
    &[("URL", "http://a.example"), ("PASSWORD", "changeme")],
    "forward.targets.central.username: and a password are set together"
)]
#[case::two_passwords(
    &[("URL", "http://a.example"), ("USERNAME", "edge"), ("PASSWORD", "changeme"), ("PASSWORD_FILE", "/run/p")],
    "forward.targets.central.password_file (from EDGEWIT_FORWARD__TARGETS__CENTRAL__PASSWORD_FILE): and password \
     cannot both be set"
)]
#[case::a_password_in_the_data_directory(
    &[("URL", "http://a.example"), ("USERNAME", "edge"), ("PASSWORD_FILE", "/data/p")],
    "forward.targets.central.password_file (from EDGEWIT_FORWARD__TARGETS__CENTRAL__PASSWORD_FILE): must be outside \
     data_dir"
)]
#[case::authorities_without_https(
    &[("URL", "http://a.example"), ("CA_FILE", "/ca.pem")],
    "forward.targets.central.ca_file (from EDGEWIT_FORWARD__TARGETS__CENTRAL__CA_FILE): needs an https:// url"
)]
fn a_target_that_cannot_work_is_refused(#[case] fields: &[(&str, &str)], #[case] reason: &str) {
    let vars: Vec<(String, &str)> = fields
        .iter()
        .map(|(field, value)| {
            (
                format!("EDGEWIT_FORWARD__TARGETS__CENTRAL__{field}"),
                *value,
            )
        })
        .collect();
    let vars: Vec<(&str, &str)> = vars
        .iter()
        .map(|(name, value)| (name.as_str(), *value))
        .collect();
    let error = from_env(&vars).expect_err("a refused config").to_string();
    assert_eq!(error, format!("invalid config: {reason}"));
}

#[test]
fn an_unknown_field_is_an_unknown_variable() {
    let error = from_env(&[("EDGEWIT_FORWARD__TARGETS__CENTRAL__TOKEN", "changeme")])
        .expect_err("a refused config")
        .to_string();
    assert_eq!(
        error,
        "unknown environment variable: EDGEWIT_FORWARD__TARGETS__CENTRAL__TOKEN"
    );
}
