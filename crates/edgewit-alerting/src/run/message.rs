//! A message that an action makes, and what became of it.

use serde_json::{Value, json};

/// The subject of a message without one.
const TITLE: &str = "Alerting-Notification Action";

/// A message about the alerts at `about` in [`super::Outcome::alerts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub action: String,
    pub(super) name: String,
    pub channel: String,
    pub(super) subject: Option<String>,
    pub text: String,
    pub about: Vec<usize>,
    pub fate: Fate,
}

/// What became of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fate {
    /// Still to be sent.
    Ready,
    /// Not sent, because another was sent a short while ago.
    Waits,
    /// Sent at the time, with what the channel answered; `None` when it was only tried.
    Sent(i64, Option<String>),
    Failed(i64, String),
}

impl Message {
    #[must_use]
    pub fn title(&self) -> &str {
        self.subject
            .as_deref()
            .filter(|title| !title.is_empty())
            .unwrap_or(TITLE)
    }

    /// As the answer shows it, with the text while there is `room`.
    pub(super) fn render(&self, room: &mut usize) -> Value {
        let mut output = json!({});
        let (at, error) = match &self.fate {
            Fate::Ready | Fate::Waits => (None, None),
            Fate::Sent(at, answer) => {
                let subject = self.subject.as_deref().unwrap_or("");
                if let Some(left) = room.checked_sub(subject.len() + self.text.len()) {
                    *room = left;
                    output = json!({"subject": subject, "message": self.text});
                }
                if let Some(answer) = answer {
                    output["messageId"] = json!(answer);
                }
                (Some(at), None)
            }
            Fate::Failed(at, error) => (Some(at), Some(error)),
        };
        json!({
            "id": self.action,
            "name": self.name,
            "output": output,
            "throttled": self.fate == Fate::Waits,
            "executionTime": at,
            "error": error,
        })
    }
}
