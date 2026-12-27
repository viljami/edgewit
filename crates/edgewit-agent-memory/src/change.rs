//! What a request may change about a memory, and what one shows.

use edgewit_ml::{Refusal, fields::object};
use serde_json::{Map, Value};

use crate::{
    CONTAINER, CREATED, EMBEDDING, MEMORY, NAMESPACE, OWNER, TAGS, UPDATED, expiry::PINNED,
    kind::Kind, retention::disabled,
};

/// Why what was said cannot be pinned.
pub(crate) const NO_PINNED_WORDS: &str = "pinned field is not supported for working memory type. To preserve a conversation, pin the session instead.";

/// The fields `names` of `document`, those that it has.
pub(crate) fn picked(document: &Value, names: &[&str]) -> Value {
    let has = |name: &&str| {
        let value = document.get(*name).filter(|value| !value.is_null())?;
        Some(((*name).to_owned(), value.clone()))
    };
    names.iter().filter_map(has).collect::<Map<_, _>>().into()
}

/// The memory `document` of `kind` as OpenSearch shows it.
#[must_use]
pub fn show(kind: Kind, document: &Value) -> Value {
    let names: &[&str] = match kind {
        Kind::Sessions => &[
            OWNER,
            CONTAINER,
            "summary",
            CREATED,
            UPDATED,
            "metadata",
            "agents",
            "additional_info",
            NAMESPACE,
            PINNED,
        ],
        Kind::Working => &[
            CONTAINER,
            "payload_type",
            "messages",
            "message_id",
            "binary_data",
            "structured_data",
            "structured_data_blob",
            NAMESPACE,
            "namespace_size",
            "infer",
            "metadata",
            TAGS,
            CREATED,
            UPDATED,
            OWNER,
            "checkpoint_id",
        ],
        Kind::LongTerm => &[
            MEMORY,
            "strategy_type",
            TAGS,
            NAMESPACE,
            "namespace_size",
            CREATED,
            UPDATED,
            EMBEDDING,
            OWNER,
            "strategy_id",
            PINNED,
        ],
        Kind::History => &[
            OWNER,
            CONTAINER,
            "memory_id",
            "action",
            "before",
            "after",
            NAMESPACE,
            "namespace_size",
            TAGS,
            CREATED,
            "error",
            PINNED,
        ],
    };
    picked(document, names)
}

/// The memory `document` of `kind` after the change that `body` describes; other fields in it change nothing. Only a cluster
/// that `expires` memories has pinned ones.
///
/// # Errors
///
/// Nothing is to be changed, or it cannot be.
pub fn update(
    kind: Kind,
    mut document: Value,
    body: &Value,
    expires: bool,
    now: i64,
) -> Result<Value, Refusal> {
    let fields = object(body, "memory")?;
    if fields.is_empty() {
        return Err(Refusal::bad("Text cannot be null or empty"));
    }
    if fields.contains_key(PINNED) {
        if !expires {
            return Err(disabled(PINNED));
        }
        if kind == Kind::Working {
            return Err(Refusal::bad(NO_PINNED_WORDS));
        }
    }
    // The first names are of what the memory says: changing them makes it a newer one.
    let (says, about): (&[&str], &[&str]) = match kind {
        Kind::Sessions => (
            &["summary"],
            &["metadata", "agents", "additional_info", PINNED],
        ),
        Kind::Working => (
            &[
                "messages",
                "binary_data",
                "structured_data",
                "structured_data_blob",
            ],
            &["metadata", TAGS],
        ),
        Kind::LongTerm => (&[MEMORY], &[TAGS, PINNED]),
        Kind::History => return Err(Refusal::status(404, "Can't update memory history")),
    };
    for name in says.iter().chain(about) {
        if let Some(value) = fields.get(*name) {
            document[*name] = value.clone();
        }
    }
    if says.iter().any(|name| fields.contains_key(*name)) {
        document[UPDATED] = now.into();
    }
    if let Some(document) = document.as_object_mut() {
        // The pipeline of the index makes a new one.
        document.remove(EMBEDDING);
    }
    Ok(document)
}

#[cfg(test)]
mod tests;
