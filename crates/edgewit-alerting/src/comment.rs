//! Comments on alerts: what somebody who takes care of one writes for the next.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Refusal, time};

/// What the names of the indices that comments are kept in begin with, as in OpenSearch.
pub const HISTORY: &str = ".opensearch-alerting-comments-history-";

/// Who may change the comments of others.
const ADMIN: &str = "all_access";

/// The fields as OpenSearch keeps them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    /// The alert.
    pub entity_id: String,
    entity_type: String,
    content: String,
    created_time: i64,
    last_updated_time: Option<i64>,
    user: Option<Author>,
}

/// Who wrote it. None when security was off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Author {
    pub name: String,
}

impl Comment {
    /// A new one on `alert`.
    #[must_use]
    pub fn new(alert: String, content: String, author: Option<Author>, now: i64) -> Self {
        Self {
            entity_id: alert,
            entity_type: "alert".to_owned(),
            content,
            created_time: now,
            last_updated_time: None,
            user: author,
        }
    }

    /// Replaces what it says.
    pub fn change(&mut self, content: String, now: i64) {
        self.content = content;
        self.last_updated_time = Some(now);
    }

    /// Whether the user `name` with `roles` may change or delete it. Everybody may what nobody signed.
    #[must_use]
    pub fn is_open_to<'a>(&self, name: &str, mut roles: impl Iterator<Item = &'a String>) -> bool {
        let author = self.user.as_ref();
        author.is_none_or(|author| author.name == name) || roles.any(|role| role == ADMIN)
    }

    /// The comment as the API shows it: only the name of who wrote it.
    #[must_use]
    pub fn render(&self) -> Value {
        json!({
            "entity_id": self.entity_id,
            "entity_type": self.entity_type,
            "content": self.content,
            "created_time": self.created_time,
            "last_updated_time": self.last_updated_time,
            "user": self.user.as_ref().map(|author| &author.name),
        })
    }

    /// What messages can say about it.
    #[must_use]
    pub fn model(&self) -> Value {
        json!({
            "created_time": time(self.created_time),
            "last_updated_time": self.last_updated_time.map(time),
            "content": self.content,
            "user": self.user.as_ref().map(|author| &author.name),
        })
    }
}

/// What the comment in `body` says, in at most `most` characters, as Java counts them.
///
/// # Errors
///
/// It says nothing, or too much.
pub fn content(body: &Value, most: usize) -> Result<String, Refusal> {
    let content = &body["content"];
    if !content.is_null() && !content.is_string() {
        return Err(Refusal::bad(format!(
            "[content] must be a text, not {content}"
        )));
    }
    let content = content.as_str().filter(|content| !content.is_empty());
    let content = content.ok_or_else(|| Refusal::bad("Missing comment content"))?;
    if content.encode_utf16().count() > most {
        return Err(Refusal::bad(format!(
            "Comment content exceeds max length of {most} characters"
        )));
    }
    Ok(content.to_owned())
}

/// The settings and mappings of the indices that comments are kept in.
#[must_use]
pub fn index() -> Value {
    let date = json!({"type": "date", "format": "strict_date_time||epoch_millis"});
    let words =
        json!({"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}});
    json!({
        "settings": {"index": {"hidden": true, "number_of_shards": 1, "auto_expand_replicas": "0-1"}},
        "mappings": {"dynamic": false, "properties": {
            "entity_id": {"type": "keyword"},
            "content": {"type": "text"},
            "created_time": date,
            "last_updated_time": date,
            "user": {"properties": {"name": words}},
        }},
    })
}

#[cfg(test)]
mod tests;
