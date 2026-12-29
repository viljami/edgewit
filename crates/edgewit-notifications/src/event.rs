//! What a request to send a message holds: whose message it is, and its text (ADR 0471).

use serde_json::{Map, Value, json};

use crate::Refusal;

/// How bad what happened is, by its names in the plugin; `none` is any other one.
const SEVERITIES: &[&str] = &["high", "info", "critical"];

/// What a message tells of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub title: String,
    pub reference: String,
    pub severity: &'static str,
    pub tags: Vec<String>,
}

/// A message as a request brings it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub source: Source,
    pub text: String,
    /// Whether it brings a text in HTML or a file, which Edgewit does not send.
    has_more: bool,
}

impl Source {
    /// A message `title` about `reference`, of the severity `info`.
    #[must_use]
    pub fn new(title: String, reference: String) -> Self {
        Self {
            title,
            reference,
            severity: "info",
            tags: Vec::new(),
        }
    }

    fn parse(source: &Value) -> Result<Self, Refusal> {
        let source = object(source)?;
        let tags = source.get("tags").map_or(Ok(Vec::new()), tags)?;
        let severity = text(source, "severity")?.map_or("info", |given| {
            let known = SEVERITIES.iter().find(|severity| **severity == given);
            known.copied().unwrap_or("none")
        });
        let absent = |field| Refusal::bad(format!("{field} field absent"));
        let title = text(source, "title")?.ok_or_else(|| absent("title"))?;
        let reference = text(source, "reference_id")?.ok_or_else(|| absent("reference_id"))?;
        if title.is_empty() {
            return Err(Refusal::bad("name is null or empty"));
        }
        Ok(Self {
            title,
            reference,
            severity,
            tags,
        })
    }

    /// It as an answer shows it.
    #[must_use]
    pub fn render(&self) -> Value {
        json!({
            "title": self.title,
            "reference_id": self.reference,
            "severity": self.severity,
            "tags": self.tags,
        })
    }
}

impl Event {
    /// The message that `body` holds.
    ///
    /// # Errors
    ///
    /// 400 for a field that is missing, unknown or of another type.
    pub fn parse(body: &Value) -> Result<Self, Refusal> {
        let body = object(body)?;
        let known = |name: &&String| !matches!(name.as_str(), "event_source" | "channel_message");
        if let Some(name) = body.keys().find(known) {
            return Err(Refusal::bad(format!("Unexpected field {name}")));
        }
        let source = body.get("event_source").map(Source::parse).transpose()?;
        let message = body.get("channel_message").map(object).transpose()?;
        let required = |field| Refusal::bad(format!("{field} is required"));
        let source = source.ok_or_else(|| required("event_source"))?;
        let message = message.ok_or_else(|| required("channel_message"))?;
        let Some(text) = text(message, "text_description")? else {
            return Err(Refusal::bad("text_description not present"));
        };
        if text.is_empty() {
            return Err(Refusal::bad("text message part is null or empty"));
        }
        let has = |field| message.get(field).is_some_and(|value| !value.is_null());
        Ok(Self {
            source,
            text,
            has_more: has("html_description") || has("attachment"),
        })
    }

    /// Checks that the title and the text are at most as long as `title` and `text`, counted as Java does, and that
    /// there is nothing else.
    ///
    /// # Errors
    ///
    /// 400 for one that is too long, a title of several lines, a text in HTML and a file.
    pub fn check(&self, title: usize, text: usize) -> Result<(), Refusal> {
        let refused = |reason: String| Err(Refusal::status(400, reason));
        let length = |text: &str| text.encode_utf16().count();
        if length(&self.source.title) > title {
            return refused(format!(
                "event_source.title must be at most {title} characters"
            ));
        }
        if self.source.title.chars().any(char::is_control) {
            return refused(
                "event_source.title must not contain line breaks or control characters".to_owned(),
            );
        }
        if length(&self.text) > text {
            return refused(format!(
                "channel_message.text_description must be at most {text} characters"
            ));
        }
        if self.has_more {
            return refused(
                "channel_message.html_description and attachments are disabled for this API"
                    .to_owned(),
            );
        }
        Ok(())
    }
}

fn object(value: &Value) -> Result<&Map<String, Value>, Refusal> {
    value
        .as_object()
        .ok_or_else(|| expected("START_OBJECT", value))
}

/// The text of `field`, a number or a boolean as it is written.
fn text(fields: &Map<String, Value>, field: &str) -> Result<Option<String>, Refusal> {
    Ok(match fields.get(field) {
        None => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(value @ (Value::Number(_) | Value::Bool(_))) => Some(value.to_string()),
        Some(value) => {
            let reason = format!("Can't get text on a {}", token(value));
            return Err(Refusal::bad(reason));
        }
    })
}

fn tags(value: &Value) -> Result<Vec<String>, Refusal> {
    let list = value
        .as_array()
        .ok_or_else(|| expected("START_ARRAY", value))?;
    let texts = list.iter().map(|tag| match tag {
        Value::String(tag) => Ok(tag.clone()),
        Value::Number(_) | Value::Bool(_) => Ok(tag.to_string()),
        _ => Err(Refusal::bad(format!("Can't get text on a {}", token(tag)))),
    });
    texts.collect()
}

fn expected(wanted: &str, found: &Value) -> Refusal {
    let found = token(found);
    Refusal {
        kind: "parsing_exception",
        ..Refusal::bad(format!(
            "Failed to parse object: expecting token of type [{wanted}] but found [{found}]"
        ))
    }
}

/// What OpenSearch's parser calls the first token of `value`.
fn token(value: &Value) -> &'static str {
    match value {
        Value::Null => "VALUE_NULL",
        Value::Bool(_) => "VALUE_BOOLEAN",
        Value::Number(_) => "VALUE_NUMBER",
        Value::String(_) => "VALUE_STRING",
        Value::Array(_) => "START_ARRAY",
        Value::Object(_) => "START_OBJECT",
    }
}

#[cfg(test)]
mod tests;
