//! `notifications.*`: from variables and a file, and what is refused, without a value in the error.

use rstest::rstest;

use crate::config::{Config, ConfigError, load};

fn from_env(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
    let env = vars
        .iter()
        .map(|(name, value)| {
            (
                format!("EDGEWIT_NOTIFICATIONS__{name}"),
                (*value).to_owned(),
            )
        })
        .chain([("EDGEWIT_DATA_DIR".to_owned(), "/data".to_owned())]);
    load(Vec::new(), env)
}

#[test]
fn a_login_and_the_denied_hosts_come_from_variables() {
    let config = from_env(&[
        ("EMAIL__OPS__HOST", "mail.example"),
        ("EMAIL__OPS__USERNAME", "edge"),
        ("EMAIL__OPS__PASSWORD", "changeme"),
        ("HOST_DENY_LIST", "10.0.0.0/8, db.example"),
        ("CA_FILE", "/etc/ca.pem"),
    ])
    .expect("a valid config");
    let account = &config.notifications.email["ops"];
    assert_eq!(account.username.as_deref(), Some("edge"));
    assert_eq!(account.host.as_deref(), Some("mail.example"));
    let denied = &config.notifications.host_deny_list;
    assert_eq!(denied, &["10.0.0.0/8", "db.example"]);
    assert!(!format!("{config:?}").contains("changeme"));
}

#[rstest]
#[case::no_password(
    &[("EMAIL__OPS__HOST", "h"), ("EMAIL__OPS__USERNAME", "edge")],
    "email.ops.host",
    "a username and a password are set together"
)]
#[case::no_user(
    &[("EMAIL__OPS__HOST", "h"), ("EMAIL__OPS__PASSWORD", "changeme")],
    "email.ops.host",
    "a username and a password are set together"
)]
#[case::no_host(
    &[("EMAIL__OPS__USERNAME", "edge"), ("EMAIL__OPS__PASSWORD", "changeme")],
    "email.ops.host",
    "a username and a password are set together"
)]
#[case::two_passwords(
    &[("EMAIL__OPS__USERNAME", "edge"), ("EMAIL__OPS__PASSWORD", "changeme"), ("EMAIL__OPS__PASSWORD_FILE", "/p")],
    "email.ops.password_file",
    "and password cannot both be set"
)]
#[case::a_password_in_the_data_directory(
    &[("EMAIL__OPS__HOST", "h"), ("EMAIL__OPS__USERNAME", "edge"), ("EMAIL__OPS__PASSWORD_FILE", "/data/p")],
    "email.ops.password_file",
    "must be outside data_dir"
)]
#[case::no_network(&[("HOST_DENY_LIST", "10.0.0.0/99")], "host_deny_list", "lists hosts, addresses, and networks")]
#[case::no_field(&[("EMAIL__OPS__PORT", "25")], "", "unknown environment variable: EDGEWIT_NOTIFICATIONS__EMAIL__OPS__PORT")]
fn settings_that_cannot_work_stop_the_start(
    #[case] vars: &[(&str, &str)],
    #[case] key: &str,
    #[case] reason: &str,
) {
    let error = from_env(vars).expect_err("a refusal").to_string();
    assert!(error.contains(key) && error.contains(reason), "{error}");
    assert!(!error.contains("changeme"), "{error}");
}

#[test]
fn a_password_file_outside_the_data_directory_is_fine() {
    let vars = [
        ("EMAIL__OPS__HOST", "mail.example"),
        ("EMAIL__OPS__USERNAME", "edge"),
        ("EMAIL__OPS__PASSWORD_FILE", "/run/secrets/p"),
    ];
    assert!(from_env(&vars).is_ok());
}
