//! The `webhook` sink: one HTTP request per event to `webhook.url`, shaped as `webhook.format` says, as the plugin's
//! `WebhookSink` sends it. Only a `200` answer is a success; any other answer, or none within five seconds, sends the
//! event to the server log instead.

use std::time::Duration;

use axum::body::Bytes;
use axum::http::{HeaderMap, HeaderValue, Method, Uri, header};
use edgewit_cluster::client::Client;
use serde_json::{Value, json};

use super::tls::{self, Verify};
use crate::config::audit::{Audit, WebhookFormat};

/// How long the webhook has to answer.
const TIMEOUT: Duration = Duration::from_secs(5);

/// A webhook and the client that reaches it.
pub struct Webhook {
    client: Client,
    /// `host[:port]`.
    addr: String,
    /// The URL's path and query.
    path: String,
    format: WebhookFormat,
}

impl Webhook {
    /// The webhook `settings` describe.
    ///
    /// # Errors
    ///
    /// The URL is not one, or a TLS file cannot be read.
    pub fn new(settings: &Audit) -> Result<Self, String> {
        let url = settings.webhook.url.as_deref().unwrap_or_default();
        let uri: Uri = url
            .parse()
            .map_err(|_| "security.audit.webhook.url is not a URL".to_owned())?;
        let addr = uri
            .authority()
            .ok_or_else(|| "security.audit.webhook.url names no host".to_owned())?
            .to_string();
        let path = uri
            .path_and_query()
            .map_or_else(|| "/".to_owned(), ToString::to_string);
        let tls = (uri.scheme_str() == Some("https"))
            .then(|| {
                let ssl = &settings.webhook.ssl;
                let authorities = ssl
                    .pemtrustedcas_filepath
                    .as_deref()
                    .map(|file| (file, "security.audit.webhook.ssl.pemtrustedcas_filepath"));
                let verify = if ssl.verify {
                    Verify::Full
                } else {
                    Verify::Nothing
                };
                tls::config(authorities.as_slice(), verify, None)
            })
            .transpose()?;
        Ok(Self {
            client: Client::with_tls(super::basic(settings), tls),
            addr,
            path,
            format: settings.webhook.format,
        })
    }

    /// Sends `event`.
    ///
    /// # Errors
    ///
    /// The webhook cannot be reached, or does not answer `200`.
    pub async fn send(&self, event: &Value) -> Result<(), String> {
        let (method, path, content_type, body) = request(self.format, &self.path, event);
        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        let reply = self
            .client
            .send(
                &self.addr,
                method,
                &path,
                &headers,
                Bytes::from(body),
                TIMEOUT,
            )
            .await
            .map_err(|err| format!("cannot reach the audit webhook: {err}"))?;
        if reply.status.as_u16() != 200 {
            return Err(format!("the audit webhook answered {}", reply.status));
        }
        Ok(())
    }
}

/// The request of `event` in `format` to the URL path `path`: method, path, content type and body.
#[must_use]
pub fn request(
    format: WebhookFormat,
    path: &str,
    event: &Value,
) -> (Method, String, &'static str, String) {
    const TEXT: &str = "text/plain; charset=UTF-8";
    const JSON: &str = "application/json; charset=UTF-8";
    match format {
        WebhookFormat::UrlParameterGet => (
            Method::GET,
            format!("{path}{}", url_parameters(event)),
            TEXT,
            String::new(),
        ),
        WebhookFormat::UrlParameterPost => (
            Method::POST,
            format!("{path}{}", url_parameters(event)),
            TEXT,
            String::new(),
        ),
        WebhookFormat::Text => (Method::POST, path.to_owned(), TEXT, text(event)),
        WebhookFormat::Json => (Method::POST, path.to_owned(), JSON, event.to_string()),
        WebhookFormat::Slack => (
            Method::POST,
            path.to_owned(),
            JSON,
            json!({"text": text(event)}).to_string(),
        ),
    }
}

/// `field: value` lines of the fields with a value, as the plugin's `AuditMessage.toText`.
#[must_use]
pub fn text(event: &Value) -> String {
    fields(event)
        .filter_map(|(key, value)| value.map(|value| format!("{key}: {value}")))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The fields as a query string, `?` first, as the plugin's `AuditMessage.toUrlParameters`; a field without a value
/// is named alone.
#[must_use]
pub fn url_parameters(event: &Value) -> String {
    let mut query = String::new();
    for (key, value) in fields(event) {
        query.push(if query.is_empty() { '?' } else { '&' });
        query.push_str(&encode(key));
        if let Some(value) = value {
            query.push('=');
            query.push_str(&encode(&value));
        }
    }
    query
}

/// Each field and its value as text: a string as it is, any other value as JSON; `None` for null or empty.
fn fields(event: &Value) -> impl Iterator<Item = (&str, Option<String>)> {
    event.as_object().into_iter().flatten().map(|(key, value)| {
        let text = match value {
            Value::Null => None,
            Value::String(text) => Some(text.clone()),
            other => Some(other.to_string()),
        };
        (key.as_str(), text.filter(|text| !text.is_empty()))
    })
}

/// `text` percent-encoded but for the unreserved characters.
fn encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            encoded.push('%');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0xF)]));
        }
    }
    encoded
}

#[cfg(test)]
mod tests;
