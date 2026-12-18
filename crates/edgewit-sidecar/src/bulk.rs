//! The `_bulk` request a batch becomes, and what each part of Edgewit's answer means for its message (ADR 0030).
//!
//! Every document is a `create` with an `_id` from the message's place in its broker, so sending a message again is
//! safe: the copy answers 409 and changes nothing.

use serde_json::{Value, json};

/// One message as a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doc {
    pub id: String,
    /// The message's JSON object, on one line.
    pub source: String,
}

impl Doc {
    /// The document for a message's `payload`.
    ///
    /// # Errors
    ///
    /// The payload is not a JSON object: such a message is rejected, as Edgewit would reject it.
    pub fn new(id: String, payload: &[u8]) -> Result<Self, String> {
        match serde_json::from_slice::<Value>(payload) {
            Ok(object @ Value::Object(_)) => Ok(Self {
                id,
                source: object.to_string(),
            }),
            Ok(_) => Err("the message is not a JSON object".to_owned()),
            Err(err) => Err(format!("the message is not JSON: {err}")),
        }
    }
}

/// What became of one document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Written now, or before (409): the message may be acknowledged.
    Delivered,
    /// Send it again later; the reason is logged.
    Retry(String),
    /// The document can never be written; the message is acknowledged without it and the reason logged.
    Rejected(String),
}

/// What Edgewit's answer to a whole request means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// One outcome per document, in order.
    Items(Vec<Outcome>),
    /// Nothing was decided: send every document again later.
    RetryAll(String),
    /// Edgewit refused the request itself (400 or 413), so one of its documents is at fault: send the halves apart.
    Split(String),
}

/// The NDJSON body that creates `docs` in `index`.
#[must_use]
pub fn body(index: &str, docs: &[&Doc]) -> String {
    let mut body = String::new();
    for doc in docs {
        body.push_str(&json!({"create": {"_index": index, "_id": doc.id}}).to_string());
        body.push('\n');
        body.push_str(&doc.source);
        body.push('\n');
    }
    body
}

/// Reads Edgewit's answer (`status` and `body`) to a request that carried `count` documents.
#[must_use]
pub fn answer(status: u16, body: &[u8], count: usize) -> Answer {
    let reason = || format!("HTTP {status}: {}", error_reason(body));
    match status {
        200 => {}
        400 | 413 => return Answer::Split(reason()),
        _ => return Answer::RetryAll(reason()),
    }
    let Ok(answer) = serde_json::from_slice::<Value>(body) else {
        return Answer::RetryAll("the answer is not JSON".to_owned());
    };
    let Some(items) = answer["items"].as_array() else {
        return Answer::RetryAll(format!("the answer has no items: {answer}"));
    };
    if items.len() != count {
        return Answer::RetryAll(format!(
            "the answer has {} items for {count} documents",
            items.len()
        ));
    }
    Answer::Items(items.iter().map(|item| outcome(&item["create"])).collect())
}

/// One item: 2xx and 409 delivered; a missing index, 429 and 5xx retried; any other 4xx rejected.
fn outcome(item: &Value) -> Outcome {
    let status = item["status"].as_u64().unwrap_or(0);
    let reason = || {
        format!(
            "{status} {}: {}",
            item["error"]["type"].as_str().unwrap_or("error"),
            item["error"]["reason"]
                .as_str()
                .unwrap_or("no reason given")
        )
    };
    match status {
        200..=299 | 409 => Outcome::Delivered,
        404 | 429 | 500.. => Outcome::Retry(reason()),
        400..=499 => Outcome::Rejected(reason()),
        _ => Outcome::Retry(format!("an item without a status: {item}")),
    }
}

/// The `error.reason` of an OpenSearch error body, or the body itself.
fn error_reason(body: &[u8]) -> String {
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|error| error["error"]["reason"].as_str().map(str::to_owned))
        .unwrap_or_else(|| String::from_utf8_lossy(body).chars().take(200).collect())
}

#[cfg(test)]
mod tests;
