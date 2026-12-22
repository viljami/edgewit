use rstest::rstest;

use super::{AuditType, WebhookFormat};
use crate::config::{Config, ConfigError, load};

fn load_env(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
    let mut env = vec![("EDGEWIT_DATA_DIR".to_owned(), "/d".to_owned())];
    env.extend(
        vars.iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
    );
    load(Vec::<String>::new(), env)
}

#[test]
fn the_webhook_settings_come_from_opensearch_variables() {
    let config = load_env(&[
        ("plugins.security.audit.type", "webhook"),
        (
            "plugins.security.audit.config.webhook.url",
            "https://hooks.example.com/audit",
        ),
        ("plugins.security.audit.config.webhook.format", "slack"),
        ("plugins.security.audit.config.webhook.ssl.verify", "false"),
        ("plugins.security.audit.config.username", "auditor"),
        ("plugins.security.audit.config.password", "changeme"),
    ])
    .unwrap();
    let audit = &config.security.audit;
    assert_eq!(audit.kind, AuditType::Webhook);
    assert_eq!(
        audit.webhook.url.as_deref(),
        Some("https://hooks.example.com/audit")
    );
    assert_eq!(audit.webhook.format, WebhookFormat::Slack);
    assert!(!audit.webhook.ssl.verify);
    assert_eq!(audit.username.as_deref(), Some("auditor"));
    assert_eq!(
        audit.password.as_ref().map(|password| password.0.as_str()),
        Some("changeme")
    );
    assert_eq!(format!("{:?}", audit.password), "Some(***)");
}

#[test]
fn the_external_settings_come_from_edgewit_variables() {
    let config = load_env(&[
        ("EDGEWIT_SECURITY__AUDIT__TYPE", "external_opensearch"),
        ("EDGEWIT_SECURITY__AUDIT__HTTP_ENDPOINTS", "a:9200, b:9200"),
        ("EDGEWIT_SECURITY__AUDIT__ENABLE_SSL", "true"),
        ("EDGEWIT_SECURITY__AUDIT__VERIFY_HOSTNAMES", "false"),
    ])
    .unwrap();
    let audit = &config.security.audit;
    assert_eq!(audit.kind, AuditType::ExternalOpensearch);
    assert_eq!(audit.http_endpoints, ["a:9200", "b:9200"]);
    assert!(audit.enable_ssl);
    assert!(!audit.verify_hostnames);
}

#[rstest]
#[case::upper("URL_PARAMETER_GET", WebhookFormat::UrlParameterGet)]
#[case::lower("url_parameter_post", WebhookFormat::UrlParameterPost)]
#[case::json("Json", WebhookFormat::Json)]
#[case::text("TEXT", WebhookFormat::Text)]
fn webhook_formats_are_named_in_any_case(#[case] name: &str, #[case] format: WebhookFormat) {
    let config = load_env(&[("EDGEWIT_SECURITY__AUDIT__WEBHOOK__FORMAT", name)]).unwrap();
    assert_eq!(config.security.audit.webhook.format, format);
}

#[test]
fn the_webhook_format_is_text_by_default() {
    assert_eq!(
        load_env(&[]).unwrap().security.audit.webhook.format,
        WebhookFormat::Text
    );
}

#[rstest]
#[case::no_url(
    &[("plugins.security.audit.type", "webhook")],
    "security.audit.webhook.url",
    "is needed with security.audit.type = \"webhook\""
)]
#[case::not_http(
    &[("plugins.security.audit.type", "webhook"), ("plugins.security.audit.config.webhook.url", "ftp://x/test-token")],
    "security.audit.webhook.url",
    "must be an http:// or https:// URL"
)]
#[case::user_without_password(
    &[("plugins.security.audit.config.username", "auditor")],
    "security.audit.password",
    "and security.audit.username are set together"
)]
#[case::client_auth_without_files(
    &[
        ("plugins.security.audit.type", "external_opensearch"),
        ("plugins.security.audit.config.enable_ssl", "true"),
        ("plugins.security.audit.config.enable_ssl_client_auth", "true"),
    ],
    "security.audit.enable_ssl_client_auth",
    "needs security.audit.pemcert_filepath and security.audit.pemkey_filepath"
)]
#[case::unknown_format(
    &[("plugins.security.audit.config.webhook.format", "xml")],
    "security.audit.webhook.format",
    "unknown webhook format `xml`"
)]
fn unusable_audit_settings_stop_startup(
    #[case] vars: &[(&str, &str)],
    #[case] key: &str,
    #[case] reason: &str,
) {
    let message = load_env(vars).unwrap_err().to_string();
    assert!(message.contains(key), "{message}");
    assert!(message.contains(reason), "{message}");
}

#[test]
fn secrets_are_never_echoed() {
    let message = load_env(&[
        ("plugins.security.audit.type", "webhook"),
        (
            "plugins.security.audit.config.webhook.url",
            "ftp://x/test-token",
        ),
    ])
    .unwrap_err()
    .to_string();
    assert!(!message.contains("test-token"), "{message}");
}
