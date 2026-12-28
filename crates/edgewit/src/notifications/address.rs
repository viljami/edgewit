//! The addresses that a policy holds itself, as channels to send to (ADR 0305).

use edgewit_notifications::{Refusal, channels::Channels, config::Config};
use serde_json::{Map, Value, json};

use crate::sm_jobs::encode;

/// The id of the one channel.
pub const ID: &str = "destination";

/// The address `fields` of the type `kind`: `slack`, `chime` or `custom_webhook`.
///
/// # Errors
///
/// An address nothing can be sent to.
pub fn channel(kind: &str, fields: &Map<String, Value>) -> Result<Channels, Refusal> {
    let (kind, body) = if kind == "custom_webhook" {
        let body = json!({
            "url": webhook_url(fields),
            "header_params": fields.get("header_params"),
        });
        ("webhook", body)
    } else {
        (kind, json!(fields))
    };
    let config = json!({"name": ID, "config_type": kind, kind: body});
    let mut channels = Channels::default();
    channels.create(ID, Config::parse(&config)?, Vec::new(), 0)?;
    Ok(channels)
}

/// The `url`, or one of its parts.
fn webhook_url(fields: &Map<String, Value>) -> String {
    let text = |key: &str| {
        let text = fields.get(key).and_then(Value::as_str);
        text.filter(|text| !text.is_empty())
    };
    if let Some(url) = text("url") {
        return url.to_owned();
    }
    let mut url = format!(
        "{}://{}",
        text("scheme").unwrap_or("https"),
        text("host").unwrap_or_default()
    );
    let port = fields.get("port").and_then(Value::as_i64);
    if let Some(port) = port.filter(|port| *port != -1) {
        url.push(':');
        url.push_str(&port.to_string());
    }
    if let Some(path) = text("path") {
        url.push('/');
        url.push_str(path.trim_start_matches('/'));
    }
    let params = fields.get("query_params").and_then(Value::as_object);
    let params = params.into_iter().flatten().filter_map(|(key, value)| {
        let value = value.as_str()?;
        Some(format!("{}={}", encode(key), encode(value)))
    });
    let params: Vec<String> = params.collect();
    if !params.is_empty() {
        url.push('?');
        url.push_str(&params.join("&"));
    }
    url
}

#[cfg(test)]
mod tests;
