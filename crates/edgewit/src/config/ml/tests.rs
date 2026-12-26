//! `ml.*`: from variables, and what is refused.

use crate::config::{Config, ConfigError, load};

fn from_env(denied: &str) -> Result<Config, ConfigError> {
    let vars = [
        ("EDGEWIT_DATA_DIR", "/data"),
        ("EDGEWIT_ML__CA_FILE", "/etc/ca.pem"),
        ("EDGEWIT_ML__HOST_DENY_LIST", denied),
    ];
    let env = vars.map(|(name, value)| (name.to_owned(), value.to_owned()));
    load(Vec::new(), env)
}

#[test]
fn the_denied_hosts_and_the_authorities_come_from_variables() {
    let config = from_env("10.0.0.0/8, db.example").expect("a valid config");
    assert_eq!(config.ml.host_deny_list, ["10.0.0.0/8", "db.example"]);
    assert_eq!(config.ml.ca_file, Some("/etc/ca.pem".into()));
}

#[test]
fn a_network_that_is_none_stops_the_start() {
    let error = from_env("10.0.0.0/99").expect_err("a refusal").to_string();
    let reason = "ml.host_deny_list";
    assert!(error.contains(reason) && error.contains("lists hosts, addresses, and networks"));
    assert!(!error.contains("notifications"), "{error}");
}
