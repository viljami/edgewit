use rstest::rstest;
use serde_json::{Value, json};

use super::body;

const REDACTED: &str = "***REDACTED***";

fn env(vars: &[(&str, &str)]) -> Vec<(String, String)> {
    vars.iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn the_body_shows_settings_as_text_and_the_environment() {
    let settings = json!({
        "cluster": {"name": "site-1"},
        "writer_memory_mb": 64,
        "security": {"enabled": true, "restapi_roles_enabled": ["all_access", "auditor"]},
    });

    let body = body(&settings, &env(&[("HOME", "/root"), ("LANG", "C")]));

    let shown = &body["external_configuration"];
    assert_eq!(
        shown["opensearch_yml"],
        json!({
            "cluster": {"name": "site-1"},
            "writer_memory_mb": "64",
            "security": {"enabled": "true", "restapi_roles_enabled": ["all_access", "auditor"]},
        })
    );
    assert_eq!(
        shown["os_environment"],
        json!({"HOME": "/root", "LANG": "C"})
    );
    assert_eq!(shown["java_properties"], json!({}));
    assert_eq!(body.as_object().map(serde_json::Map::len), Some(1));
}

#[rstest]
#[case::password("OPENSEARCH_INITIAL_ADMIN_PASSWORD", "changeme")]
#[case::short_password("PGPASS", "changeme")]
#[case::secret("client_Secret", "changeme")]
#[case::token("GITHUB_TOKEN", "test-token")]
#[case::key("AWS_ACCESS_KEY_ID", "test-key")]
#[case::salt("plugins.security.compliance.salt", "changeme")]
#[case::credentials("GOOGLE_CREDENTIALS", "{}")]
#[case::webhook("webhook_url", "https://hooks.example.com/T1")]
#[case::header("Authorization", "changeme")]
#[case::login_in_a_url("PROXY", "http://user:changeme@proxy:8080/x")]
#[case::login_in_a_later_url("SIDECARS", "a=http://one/,b=http://user@two")]
#[case::password_in_a_value("JAVA_OPTS", "-Xmx1g -Dstore.Password=changeme")]
#[case::secret_in_a_value("OPTIONS", "client_secret=changeme")]
#[case::token_in_a_value("QUERY", "?token=test-token")]
#[case::pem("CERT", "-----BEGIN PRIVATE KEY-----")]
fn a_secret_is_hidden_in_the_settings_and_the_environment(#[case] name: &str, #[case] value: &str) {
    let body = body(&json!({ "a": { name: [value] } }), &env(&[(name, value)]));

    let shown = &body["external_configuration"];
    assert_eq!(shown["os_environment"][name], REDACTED);
    assert_eq!(shown["opensearch_yml"]["a"][name], json!([REDACTED]));
}

#[rstest]
#[case::url("http://proxy:8080/a@b")]
#[case::address("admin@example.com")]
#[case::word("password reset")]
fn a_value_without_a_login_is_shown(#[case] value: &str) {
    let body = body(&json!({}), &env(&[("CONTACT", value)]));

    assert_eq!(
        body["external_configuration"]["os_environment"]["CONTACT"],
        value
    );
}

/// Computed with `printf '%s' '{"java_properties":{},…}' | sha256sum`.
#[test]
fn the_checksum_is_the_sha256_of_what_is_shown() {
    let checksum = |name: &str| -> Value {
        body(&json!({"cluster": {"name": name}}), &[])["external_configuration"]["sha256_checksum"]
            .clone()
    };

    assert_eq!(
        checksum("a"),
        "dee304da241be2cb643992f71710d8880acd5c59661820c17f00cdd5ac11e27e"
    );
    assert_ne!(checksum("a"), checksum("b"));
}
