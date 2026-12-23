//! What became of a message, as the plugin reports it.

use serde_json::{Value, json};

use crate::{Refusal, channels::Entry};

/// How a message, or a mail to one address, went: like an HTTP status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub code: u16,
    pub text: String,
}

impl Status {
    #[must_use]
    pub fn new(code: u16, text: impl Into<String>) -> Self {
        Self {
            code,
            text: text.into(),
        }
    }

    #[must_use]
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.code) && self.code != MIXED
    }

    fn render(&self) -> Value {
        json!({"status_code": self.code.to_string(), "status_text": self.text})
    }
}

/// The status of a message that some of its addresses did not get.
const MIXED: u16 = 207;

/// One message to one channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub channel: String,
    pub kind: String,
    pub name: String,
    pub status: Status,
    /// How the mail to each address went.
    pub mails: Vec<(String, Status)>,
}

impl Delivery {
    /// A message to `channel` that ended with `status`. `entry` is the channel, if there is one.
    #[must_use]
    pub fn new(channel: &str, entry: Option<&Entry>, status: Status) -> Self {
        let config = entry.map(|entry| &entry.config);
        Self {
            channel: channel.to_owned(),
            kind: config
                .map_or("none", |config| config.body.kind())
                .to_owned(),
            name: config
                .map_or("invalid-config", |config| config.name.as_str())
                .to_owned(),
            status,
            mails: Vec::new(),
        }
    }

    /// With how the mail to each address went, which says how the message did.
    #[must_use]
    pub fn with_mails(mut self, mails: Vec<(String, Status)>) -> Self {
        let failed = mails
            .iter()
            .filter(|(_, status)| !status.is_success())
            .count();
        self.status = match mails.first() {
            None => Status::new(400, "the channel has no recipients"),
            Some(_) if failed == 0 => Status::new(200, "Success"),
            Some((_, first)) if failed == mails.len() => first.clone(),
            Some(_) => Status::new(MIXED, "Errors"),
        };
        self.mails = mails;
        self
    }

    fn render(&self) -> Value {
        let mails: Vec<Value> = self
            .mails
            .iter()
            .map(|(to, status)| json!({"recipient": to, "delivery_status": status.render()}))
            .collect();
        json!({
            "config_id": self.channel,
            "config_type": self.kind,
            "config_name": self.name,
            "email_recipient_status": mails,
            "delivery_status": self.status.render(),
        })
    }

    /// The answer to a request that sent this message, `title`.
    ///
    /// # Errors
    ///
    /// The message did not arrive.
    pub fn answer(&self, title: &str) -> Result<Value, Refusal> {
        if !self.status.is_success() {
            let reason = json!({"event_status_list": [self.render()]}).to_string();
            return Err(Refusal::status(self.status.code, reason));
        }
        Ok(json!({
            "event_source": {"title": title, "reference_id": self.channel, "severity": "info", "tags": []},
            "status_list": [self.render()],
        }))
    }
}

#[cfg(test)]
mod tests;
