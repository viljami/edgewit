//! The document that an update leaves, as `_source` asks to see it.

use std::sync::{Arc, OnceLock};

use serde_json::{Value, json};

use super::UpdateRequest;
use crate::{
    search::source::SourceFilter,
    shard::{Change, Outcome, Written},
    store::StoredDoc,
};

/// Keeps the document that an update leaves, from when it is made until the update is answered: another write may
/// follow at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    filter: SourceFilter,
    source: Arc<OnceLock<String>>,
}

impl Seen {
    /// What `request` asks to see of its document, if anything.
    #[must_use]
    pub fn by(request: &UpdateRequest) -> Option<Self> {
        let filter = request.source.clone().filter(|filter| filter.enabled)?;
        Some(Self {
            filter,
            source: Arc::default(),
        })
    }

    /// Keeps what `change` makes of the document `current`.
    pub fn keep(&self, change: &Change, current: Option<&StoredDoc>) {
        let source = match change {
            Change::Index(source) => Some(source),
            _ => current.map(|current| &current.source),
        };
        if let Some(source) = source {
            // An update is made once.
            let _ = self.source.set(source.clone());
        }
    }

    /// The `get` of the answer to an update that was `written`.
    #[must_use]
    pub fn get(&self, written: &Written) -> Value {
        if written.outcome == Outcome::Deleted {
            return json!({
                "_seq_no": written.seq_no,
                "_primary_term": written.primary_term,
                "found": true,
            });
        }
        let source = self.source.get().map(|source| serde_json::from_str(source));
        let source = match source {
            Some(Ok(Value::Object(source))) => Value::Object(self.filter.apply(source)),
            _ => Value::Null,
        };
        json!({
            "_seq_no": written.seq_no,
            "_primary_term": written.primary_term,
            "found": true,
            "_source": source,
        })
    }
}
