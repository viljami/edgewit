//! The documents of one kind, where OpenSearch has an index of its own for them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The most documents of one kind.
pub const MAX: usize = 10_000;

/// A document, with how often and when it was written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kept<T> {
    pub version: u64,
    pub seq_no: u64,
    pub body: T,
}

/// Documents by their ids.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Table<T> {
    /// The number of the next write.
    next: u64,
    pub entries: BTreeMap<String, Kept<T>>,
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Self {
            next: 0,
            entries: BTreeMap::new(),
        }
    }
}

impl<T> Table<T> {
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&T> {
        self.entries.get(id).map(|kept| &kept.body)
    }

    /// Whether nothing was ever written: OpenSearch has no index then.
    #[must_use]
    pub const fn is_unused(&self) -> bool {
        self.next == 0
    }

    /// Every document with its id.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &T)> {
        self.entries.iter().map(|(id, kept)| (id, &kept.body))
    }

    /// Writes a document, and gives its version and number.
    pub fn put(&mut self, id: &str, body: T) -> (u64, u64) {
        let version = self.entries.get(id).map_or(1, |kept| kept.version + 1);
        let seq_no = self.count();
        let kept = Kept {
            version,
            seq_no,
            body,
        };
        self.entries.insert(id.to_owned(), kept);
        (version, seq_no)
    }

    /// Changes a document that is there, and answers as OpenSearch does for a write to `index`.
    pub fn update(&mut self, index: &str, id: &str, body: T) -> Value {
        let written = self.put(id, body);
        answer(index, id, "updated", written)
    }

    /// Removes a document, and answers as OpenSearch does for a write to `index`.
    pub fn remove(&mut self, index: &str, id: &str) -> Value {
        let gone = self.entries.remove(id);
        let result = if gone.is_some() {
            "deleted"
        } else {
            "not_found"
        };
        let version = gone.map_or(1, |kept| kept.version + 1);
        let seq_no = self.count();
        answer(index, id, result, (version, seq_no))
    }

    fn count(&mut self) -> u64 {
        let seq_no = self.next;
        self.next += 1;
        seq_no
    }
}

fn answer(index: &str, id: &str, result: &str, (version, seq_no): (u64, u64)) -> Value {
    json!({
        "_index": index,
        "_id": id,
        "_version": version,
        "result": result,
        "forced_refresh": true,
        "_shards": {"total": 1, "successful": 1, "failed": 0},
        "_seq_no": seq_no,
        "_primary_term": 1,
    })
}

#[cfg(test)]
mod tests;
