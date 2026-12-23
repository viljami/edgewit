//! `index.remote_store.*` (ADR 0142): in which repositories an index keeps its segments and its write-ahead log. The
//! node that creates the index sets them, from its `node.attr.remote_store.*`; a client cannot, as in OpenSearch.

use serde::{Deserialize, Serialize};

use serde_json::Value;

use super::{IndexSettings, REPLICATION_TYPE, boolean, flat};
use crate::error::{ErrorKind, IndexError};

pub(super) const ENABLED: &str = "index.remote_store.enabled";
const SEGMENTS: &str = "index.remote_store.segment.repository";
const TRANSLOG: &str = "index.remote_store.translog.repository";

/// The repositories of a remote-backed index, by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteStore {
    pub segments: String,
    pub translog: String,
}

/// Whether `key` is one of these settings.
pub(super) fn is_known(key: &str) -> bool {
    [ENABLED, SEGMENTS, TRANSLOG].contains(&key)
}

/// Refuses `key` with `value` in a create body whose `replication.type` is `SEGMENT` when `segments`.
///
/// # Errors
///
/// Always, with OpenSearch's error, but for a `null`, which asks for the default.
pub(super) fn refuse_at_creation(
    key: &str,
    value: Option<&str>,
    segments: bool,
) -> Result<(), IndexError> {
    let Some(value) = value else {
        return Ok(());
    };
    if key != ENABLED {
        return Err(IndexError::illegal_argument(format!(
            "Settings {key} can only be set/enabled when {ENABLED} is set to true"
        )));
    }
    if boolean(value)? && !segments {
        return Err(needs_segments());
    }
    Err(IndexError::of(
        ErrorKind::ValidationException,
        format!(
            "Validation Failed: 1: private index setting [{ENABLED}] can not be set explicitly;"
        ),
    ))
}

/// Refuses `key` in a `PUT /{index}/_settings`.
#[must_use]
pub(super) fn refused_update(key: &str) -> IndexError {
    IndexError::of(
        ErrorKind::SettingsException,
        format!("can not update private setting [{key}]; this setting is managed by OpenSearch"),
    )
}

fn needs_segments() -> IndexError {
    IndexError::illegal_argument(format!(
        "To enable {ENABLED}, {REPLICATION_TYPE} should be set to SEGMENT"
    ))
}

impl IndexSettings {
    /// Keeps the index in the repositories `remote`: its replicas copy segments.
    pub fn keep_in(&mut self, remote: RemoteStore) {
        self.segment_replication = true;
        self.remote_store = Some(remote);
    }
}

/// Refuses a create body that asks for `DOCUMENT` replication where every new index is remote-backed.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub(crate) fn check_replication(body: &[u8]) -> Result<(), IndexError> {
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    let documents = |(key, value): &(String, Option<String>)| {
        key == REPLICATION_TYPE && value.as_deref() == Some("DOCUMENT")
    };
    if flat(&body["settings"]).iter().any(documents) {
        return Err(needs_segments());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
