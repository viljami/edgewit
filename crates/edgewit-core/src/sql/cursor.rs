//! SQL cursors (ADR 0049): a `SELECT` with `fetch_size` answers its first page and a cursor, and each `{"cursor":
//! ...}` request the next page. The cursor names the scroll the pages are read from, the statement, the page size
//! and, for a statement with `LIMIT`, the rows still to send. It is opaque to clients, `n:` and hexadecimal like
//! the plugin's.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::SqlError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    /// The scroll id.
    pub scroll: String,
    /// The statement, to read its columns again.
    pub query: String,
    pub fetch: u64,
    /// The rows still to send: with `LIMIT`, of the rows it allows that the index has; `None` without one.
    pub left: Option<u64>,
}

impl Cursor {
    /// The cursor as clients see it.
    #[must_use]
    pub fn encode(&self) -> String {
        let json = serde_json::to_vec(self).unwrap_or_default();
        let mut text = String::from("n:");
        for byte in json {
            let _ = write!(text, "{byte:02x}");
        }
        text
    }

    /// The cursor `text` encodes.
    ///
    /// # Errors
    ///
    /// The plugin's 500 "Unsupported cursor" for any other text.
    pub fn decode(text: &str) -> Result<Self, SqlError> {
        let hex = text.strip_prefix("n:").ok_or_else(unsupported)?;
        if hex.len() % 2 != 0 || !hex.is_ascii() {
            return Err(unsupported());
        }
        let bytes = (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16))
            .collect::<Result<Vec<u8>, _>>()
            .map_err(|_| unsupported())?;
        serde_json::from_slice(&bytes).map_err(|_| unsupported())
    }

    /// Whether a page of `rows` rows leaves more to read, and the cursor for them: only after a full page that
    /// `LIMIT` does not end.
    #[must_use]
    pub fn after(&self, rows: u64) -> Option<Self> {
        let left = self.left.map(|left| left.saturating_sub(rows));
        (rows >= self.fetch && left != Some(0)).then(|| Self {
            left,
            ..self.clone()
        })
    }
}

/// The plugin's 500 for text that is no cursor of its.
#[must_use]
pub fn unsupported() -> SqlError {
    SqlError {
        status: 500,
        kind: "UnsupportedOperationException".to_owned(),
        reason: "There was internal problem at backend".to_owned(),
        details: "Unsupported cursor".to_owned(),
    }
}

/// The plugin's error for a cursor whose scroll expired or was closed.
#[must_use]
pub fn expired(number: u64) -> SqlError {
    SqlError {
        status: 404,
        kind: "SearchPhaseExecutionException".to_owned(),
        reason: "Error occurred in OpenSearch engine: all shards failed".to_owned(),
        details: format!(
            "Shard[0]: SearchContextMissingException[No search context found for id [{number}]]\n\nFor more details, please send request for Json format to see the raw response from OpenSearch engine."
        ),
    }
}

#[cfg(test)]
mod tests;
