use rstest::rstest;
use toml::{Table, Value};

use super::{KEYS, OPENSEARCH_VARS, apply};

/// A setting that does not work under its own name would leave files readable without a word.
#[test]
fn every_encryption_setting_is_read_under_its_own_name() {
    let keys = KEYS.iter().filter(|key| key.starts_with("encryption."));
    for key in keys {
        assert!(OPENSEARCH_VARS.contains(&(key, key)), "{key}");
    }
}

#[rstest]
#[case::file("key_file", "/key", Value::String("/key".to_owned()))]
#[case::flag("decrypt", "true", Value::Boolean(true))]
fn a_dotted_encryption_setting(#[case] name: &str, #[case] raw: &str, #[case] expected: Value) {
    let mut table = Table::new();
    let var = (format!("encryption.{name}"), raw.to_owned());
    apply(&[var], &mut table).unwrap();
    assert_eq!(table["encryption"][name], expected);
}

/// Names keep their dots, and their case where the variable keeps it. A variable wins over the file.
#[test]
fn whom_a_user_may_act_as() {
    let mut table: Table = toml::from_str(
        "[security.authcz.rest_impersonation_user]\nboss = [\"old\"]\n\"o.p\" = [\"kept\"]\n",
    )
    .unwrap();
    let vars = [
        (
            "plugins.security.authcz.rest_impersonation_user.Jo.Doe",
            "ann, team-*",
        ),
        (
            "EDGEWIT_SECURITY__AUTHCZ__REST_IMPERSONATION_USER__BOSS",
            "bob",
        ),
    ];

    apply(
        &vars.map(|(name, raw)| (name.to_owned(), raw.to_owned())),
        &mut table,
    )
    .unwrap();

    let expected: Table = toml::from_str(
        "boss = [\"bob\"]\n\"o.p\" = [\"kept\"]\n\"Jo.Doe\" = [\"ann\", \"team-*\"]\n",
    )
    .unwrap();
    assert_eq!(
        table["security"]["authcz"]["rest_impersonation_user"],
        Value::Table(expected)
    );
}

#[test]
fn without_a_variable_nobody_acts_as_another() {
    let mut table = Table::new();

    apply(&[], &mut table).unwrap();

    assert!(table.is_empty());
}

/// The names of roles may hold dots, and endpoints are named in any case.
#[test]
fn what_a_role_may_not_ask_of_the_security_api() {
    let mut table: Table = toml::from_str(
        "[security.restapi_endpoints_disabled]\nhalf = {roles = [\"GET\"], AUDIT = [\"*\"]}\nkept = {CACHE = [\"*\"]}\n",
    )
    .unwrap();
    let vars = [
        (
            "plugins.security.restapi.endpoints_disabled.a.b.ROLES",
            "PUT, DELETE",
        ),
        ("plugins.security.restapi.endpoints_disabled.nothing", "PUT"),
        (
            "EDGEWIT_SECURITY__RESTAPI_ENDPOINTS_DISABLED__HALF__ROLES",
            "PUT",
        ),
    ];

    apply(
        &vars.map(|(name, raw)| (name.to_owned(), raw.to_owned())),
        &mut table,
    )
    .unwrap();

    let expected: Table = toml::from_str(
        "half = {ROLES = [\"PUT\"], AUDIT = [\"*\"]}\nkept = {CACHE = [\"*\"]}\n\"a.b\" = {ROLES = [\"PUT\", \"DELETE\"]}\n",
    )
    .unwrap();
    assert_eq!(
        table["security"]["restapi_endpoints_disabled"],
        Value::Table(expected)
    );
}
