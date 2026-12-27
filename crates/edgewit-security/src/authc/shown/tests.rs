use std::path::Path;

use rstest::rstest;
use serde_json::{Value, json};

use super::HIDDEN;
use crate::authc::{Authc, parse};

fn shown(text: &str) -> Value {
    let variables = |name: &str| (name == "LDAP_PASSWORD").then(|| "changeme".to_owned());
    parse(text, Path::new("."), &variables)
        .expect("a readable file")
        .shown
}

/// OpenSearch 3.10.1's own `config.yml`, and its answer to `GET api/securityconfig` with it.
#[test]
fn the_file_opensearch_ships_is_shown_as_opensearch_shows_it() {
    let shown = shown(include_str!("tests/config.yml"));
    let mut expected: Value =
        serde_json::from_str(include_str!("tests/opensearch.json")).expect("valid JSON");
    // These come from Edgewit's own settings.
    let sections = expected.as_object_mut().expect("an object");
    sections.remove("kibana").expect("kibana");
    sections.remove("api_tokens").expect("api_tokens");
    // OpenSearch shows the key.
    expected["authc"]["jwt_auth_domain"]["http_authenticator"]["config"]["signing_key"] =
        HIDDEN.into();
    assert_eq!(shown, expected);
}

#[test]
fn without_a_file_there_is_basic_authentication() {
    let shown = Authc::default().shown;
    let domain = json!({
        "http_enabled": true,
        "order": 0,
        "http_authenticator": {"type": "basic", "challenge": true, "config": {}},
        "authentication_backend": {"type": "intern", "config": {}},
    });
    assert_eq!(
        shown["authc"],
        json!({"basic_internal_auth_domain": domain})
    );
    assert_eq!(shown["authz"], json!({}));
    assert_eq!(shown["do_not_fail_on_forbidden"], false);
    assert_eq!(shown["http"]["xff"]["enabled"], false);
}

/// `config.yml` with internal users, and the lines `more` in `config.dynamic`.
fn with(more: &str) -> String {
    let basic = "{http_authenticator: {type: basic}, authentication_backend: {type: intern}}";
    format!(
        "_meta: {{type: config, config_version: 2}}\nconfig:\n  dynamic:\n    {more}\n    authc:\n      basic: {basic}\n"
    )
}

#[rstest]
#[case::left_out("do_not_fail_on_forbidden: true", "/do_not_fail_on_forbidden", json!(true))]
#[case::empty("do_not_fail_on_forbidden_empty: true", "/do_not_fail_on_forbidden_empty", json!(true))]
#[case::anonymous("http: {anonymous_auth_enabled: true}", "/http/anonymous_auth_enabled", json!(true))]
#[case::a_null("http: {xff: {remoteIpHeader: null}}", "/http/xff/remoteIpHeader", json!("X-Forwarded-For"))]
#[case::a_header("http: {xff: {remoteIpHeader: X-Ip}}", "/http/xff/remoteIpHeader", json!("X-Ip"))]
#[case::on_behalf("on_behalf_of: {enabled: false, signing_key: changeme}", "/on_behalf_of", json!({"enabled": false, "signing_key": "**********"}))]
fn a_section_is_shown(#[case] more: &str, #[case] place: &str, #[case] expected: Value) {
    assert_eq!(shown(&with(more)).pointer(place), Some(&expected));
}

#[rstest]
#[case("password", HIDDEN)]
#[case("signing_key", HIDDEN)]
#[case("client_secret", HIDDEN)]
#[case("exchange_key", HIDDEN)]
#[case("pemkey_content", HIDDEN)]
#[case("pemkey_password", HIDDEN)]
#[case("pemkey_filepath", "changeme")]
#[case("sp.signature_private_key", HIDDEN)]
#[case("sp.signature_private_key_password", HIDDEN)]
#[case("sp.signature_private_key_filepath", "changeme")]
#[case("roles_key", "changeme")]
#[case("bind_dn", "changeme")]
fn secrets_are_hidden(#[case] name: &str, #[case] expected: &str) {
    let part =
        format!("{{type: other, config: {{{name}: changeme, deep: [{{{name}: changeme}}]}}}}");
    let more = format!("authz: {{away: {{http_enabled: false, authorization_backend: {part}}}}}");
    let config = json!({name: expected, "deep": [{name: expected}]});
    let place = "/authz/away/authorization_backend/config";
    assert_eq!(shown(&with(&more)).pointer(place), Some(&config));
}
