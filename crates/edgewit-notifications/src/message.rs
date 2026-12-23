//! What a channel gets for a message: the request to Slack, Microsoft Teams, Amazon Chime or a webhook as the plugin
//! writes it, or the text of a mail.

use std::fmt::Write as _;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Uri, header::CONTENT_TYPE};
use serde_json::{Value, json};

use crate::config::Body;

/// What is sent: a title, which is a mail's subject, and a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub title: String,
    pub text: String,
}

/// A request to a channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    pub url: Uri,
    pub headers: HeaderMap,
    pub body: String,
}

const JSON: &str = "application/json; charset=UTF-8";

impl Message {
    /// The request that brings this message to the channel `body`; `None` when it takes no requests.
    #[must_use]
    pub fn request(&self, body: &Body) -> Option<Request> {
        let whole = || format!("{}\n\n{}", self.title, self.text);
        let post = |url: &Uri, body: &Value| request("POST", url, JSON, body.to_string());
        Some(match body {
            Body::Slack(url) => post(url, &json!({"text": whole()})),
            Body::Chime(url) => post(url, &json!({"Content": whole()})),
            Body::Teams(url) => post(url, &self.card()),
            Body::Webhook(hook) => {
                let text = self.text.clone();
                let mut request =
                    request(&hook.method, &hook.url, "text/plain; charset=UTF-8", text);
                for (name, value) in &hook.headers {
                    // Both were checked when the channel was made.
                    if let (Ok(name), Ok(value)) = (name.parse::<HeaderName>(), value.parse()) {
                        request.headers.insert(name, value);
                    }
                }
                request
            }
            Body::Email(_) | Body::Smtp(_) | Body::Group(_) => return None,
        })
    }

    /// The card Microsoft Teams shows.
    fn card(&self) -> Value {
        json!({
            "type": "message",
            "attachments": [{
                "contentType": "application/vnd.microsoft.card.adaptive",
                "content": {
                    "type": "AdaptiveCard",
                    "version": "1.2",
                    "body": [
                        {"type": "TextBlock", "text": self.title, "weight": "Bolder", "color": "Attention"},
                        {"type": "TextBlock", "text": self.text, "wrap": true},
                    ],
                },
            }],
        })
    }

    /// The mail that brings this message from `from` to `to`: its headers and its text, in lines of ASCII. `date` is the
    /// time as mails write it, `id` is unique.
    #[must_use]
    pub fn mail(&self, from: &str, to: &str, date: &str, id: &str) -> String {
        let domain = from.split_once('@').map_or(from, |(_, domain)| domain);
        let mut mail = String::new();
        let headers = [
            ("Date", date.to_owned()),
            ("From", from.to_owned()),
            ("To", to.to_owned()),
            ("Message-ID", format!("<{id}@{domain}>")),
            ("Subject", subject(&self.title)),
            ("MIME-Version", "1.0".to_owned()),
            ("Content-Type", "text/plain; charset=UTF-8".to_owned()),
            ("Content-Transfer-Encoding", "base64".to_owned()),
        ];
        for (name, value) in headers {
            let _ = write!(mail, "{name}: {value}\r\n");
        }
        mail.push_str("\r\n");
        let text = STANDARD.encode(&self.text);
        // Base64 is ASCII, so it can be cut anywhere.
        for line in text.as_bytes().chunks(76) {
            mail.push_str(&String::from_utf8_lossy(line));
            mail.push_str("\r\n");
        }
        mail
    }
}

fn request(method: &str, url: &Uri, content: &'static str, body: String) -> Request {
    Request {
        method: method.parse().unwrap_or(Method::POST),
        url: url.clone(),
        headers: HeaderMap::from_iter([(CONTENT_TYPE, HeaderValue::from_static(content))]),
        body,
    }
}

/// `title` as the value of `Subject`: as it is when it is short and only ASCII, else in encoded words (RFC 2047) of at
/// most 75 characters.
fn subject(title: &str) -> String {
    let is_plain = |byte: u8| matches!(byte, b' '..=b'~');
    if title.len() <= 60 && title.bytes().all(is_plain) && !title.contains("=?") {
        return title.to_owned();
    }
    let mut words = vec![String::new()];
    for c in title.chars() {
        if words
            .last()
            .is_none_or(|word| word.len() + c.len_utf8() > 45)
        {
            words.push(String::new());
        }
        if let Some(word) = words.last_mut() {
            word.push(c);
        }
    }
    let encoded = words
        .iter()
        .map(|word| format!("=?UTF-8?B?{}?=", STANDARD.encode(word)));
    encoded.collect::<Vec<_>>().join("\r\n ")
}

#[cfg(test)]
mod tests;
