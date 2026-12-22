//! `security.audit.*` (ADR 0076): where audit events go, with the settings OpenSearch's security plugin reads under
//! `plugins.security.audit.type` and `plugins.security.audit.config.*`, the `config.` left out.

use std::{fmt, path::PathBuf};

use serde::{Deserialize, Deserializer};

/// `security.audit.*`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Audit {
    /// `plugins.security.audit.type`.
    #[serde(rename = "type")]
    pub kind: AuditType,
    /// `index`: the index of `internal_opensearch` and `external_opensearch`, a Joda date pattern.
    pub index: String,
    /// `http_endpoints`: the `host:port` of the nodes of `external_opensearch`, tried in order.
    pub http_endpoints: Vec<String>,
    /// `enable_ssl`: `external_opensearch` speaks HTTPS.
    pub enable_ssl: bool,
    /// `verify_hostnames`: the certificate of `external_opensearch` must name the host.
    pub verify_hostnames: bool,
    /// `enable_ssl_client_auth`: `external_opensearch` is shown `pemcert_filepath` and `pemkey_filepath`.
    pub enable_ssl_client_auth: bool,
    /// The authorities `external_opensearch` is trusted by, PEM; the system's without it.
    pub pemtrustedcas_filepath: Option<PathBuf>,
    pub pemcert_filepath: Option<PathBuf>,
    pub pemkey_filepath: Option<PathBuf>,
    /// `username` and `password`: HTTP basic authentication of `external_opensearch` and `webhook`.
    pub username: Option<String>,
    pub password: Option<Secret>,
    /// `webhook.*`.
    pub webhook: Webhook,
}

impl Default for Audit {
    fn default() -> Self {
        Self {
            kind: AuditType::None,
            index: "'security-auditlog-'YYYY.MM.dd".to_owned(),
            http_endpoints: Vec::new(),
            enable_ssl: false,
            verify_hostnames: true,
            enable_ssl_client_auth: false,
            pemtrustedcas_filepath: None,
            pemcert_filepath: None,
            pemkey_filepath: None,
            username: None,
            password: None,
            webhook: Webhook::default(),
        }
    }
}

/// Where audit events go. Unset, as in OpenSearch, nothing is recorded.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditType {
    #[default]
    None,
    /// The daily audit index of this cluster.
    InternalOpensearch,
    /// The daily audit index of another OpenSearch (or Edgewit) cluster, over HTTP.
    ExternalOpensearch,
    /// An HTTP endpoint, one request per event.
    Webhook,
    /// Standard output.
    Debug,
    /// The server log, target `audit`.
    Log4j,
}

/// `security.audit.webhook.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Webhook {
    pub url: Option<String>,
    pub format: WebhookFormat,
    pub ssl: WebhookSsl,
}

/// `security.audit.webhook.ssl.*`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebhookSsl {
    /// `false` trusts any certificate.
    pub verify: bool,
    /// The authorities the webhook is trusted by, PEM; the system's without it.
    pub pemtrustedcas_filepath: Option<PathBuf>,
}

impl Default for WebhookSsl {
    fn default() -> Self {
        Self {
            verify: true,
            pemtrustedcas_filepath: None,
        }
    }
}

/// How a webhook gets an event, named as the plugin's `WebhookFormat`, in any case.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum WebhookFormat {
    /// `GET` with the fields as query parameters.
    UrlParameterGet,
    /// `POST` with the fields as query parameters and no body.
    UrlParameterPost,
    /// `POST` of `field: value` lines, `text/plain`.
    #[default]
    Text,
    /// `POST` of the event, `application/json`.
    Json,
    /// `POST` of `{"text": …}` with the lines of `Text`, as a Slack webhook takes it.
    Slack,
}

impl<'de> Deserialize<'de> for WebhookFormat {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        match name.to_uppercase().as_str() {
            "URL_PARAMETER_GET" => Ok(Self::UrlParameterGet),
            "URL_PARAMETER_POST" => Ok(Self::UrlParameterPost),
            "TEXT" => Ok(Self::Text),
            "JSON" => Ok(Self::Json),
            "SLACK" => Ok(Self::Slack),
            _ => Err(serde::de::Error::custom(format!(
                "unknown webhook format `{name}`, expected one of URL_PARAMETER_GET, URL_PARAMETER_POST, TEXT, \
                 JSON, SLACK"
            ))),
        }
    }
}

/// A value never shown, in a log or an error.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

/// Why `security.audit.*` cannot work: the key at fault and the reason.
#[must_use]
pub fn check(audit: &Audit) -> Option<(&'static str, String)> {
    let url = audit.webhook.url.as_deref().unwrap_or_default();
    if audit.kind == AuditType::Webhook && url.is_empty() {
        return Some((
            "security.audit.webhook.url",
            "is needed with security.audit.type = \"webhook\"".to_owned(),
        ));
    }
    if audit.kind == AuditType::Webhook
        && !(url.starts_with("http://") || url.starts_with("https://"))
    {
        return Some((
            "security.audit.webhook.url",
            "must be an http:// or https:// URL".to_owned(),
        ));
    }
    if audit.username.is_some() != audit.password.is_some() {
        return Some((
            "security.audit.password",
            "and security.audit.username are set together".to_owned(),
        ));
    }
    let client_auth = audit.kind == AuditType::ExternalOpensearch
        && audit.enable_ssl
        && audit.enable_ssl_client_auth;
    if client_auth && (audit.pemcert_filepath.is_none() || audit.pemkey_filepath.is_none()) {
        return Some((
            "security.audit.enable_ssl_client_auth",
            "needs security.audit.pemcert_filepath and security.audit.pemkey_filepath".to_owned(),
        ));
    }
    None
}

#[cfg(test)]
mod tests;
