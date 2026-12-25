//! `index.searchable_snapshot.*` and `index.store.type: remote_snapshot` (ADR 0143): the snapshot an index is searched
//! from. `POST /_snapshot/{repository}/{snapshot}/_restore` with `storage_type: remote_snapshot` sets them; a client
//! cannot, as in OpenSearch.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{catalog::IndexMeta, error::IndexError, suggest::unknown_setting};

const STORE_TYPE: &str = "index.store.type";
const REMOTE_SNAPSHOT: &str = "remote_snapshot";
const PREFIX: &str = "index.searchable_snapshot.";

/// The snapshot whose documents an index holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Searchable {
    pub repository: String,
    pub snapshot: String,
    pub snapshot_uuid: String,
    /// The index's name in the snapshot.
    pub index: String,
}

/// Whether `key` with `value` is one of these settings.
pub(super) fn is_known(key: &str, value: Option<&str>) -> bool {
    key.starts_with(PREFIX) || (key == STORE_TYPE && value == Some(REMOTE_SNAPSHOT))
}

/// What `given`, the keys of a create body that [`is_known`] names, say.
///
/// # Errors
///
/// OpenSearch's 400 for a key that is not such a setting, and [`refused`] when one is missing: a client wrote them.
pub(super) fn parse(given: &[(String, Option<String>)]) -> Result<Option<Searchable>, IndexError> {
    if given.is_empty() {
        return Ok(None);
    }
    let names = [
        "repository",
        "snapshot_id.name",
        "snapshot_id.uuid",
        "index.id",
    ];
    let is_name = |key: &str| {
        key == STORE_TYPE
            || key
                .strip_prefix(PREFIX)
                .is_some_and(|name| names.contains(&name))
    };
    if let Some((key, _)) = given.iter().find(|(key, _)| !is_name(key)) {
        return Err(unknown_setting(key));
    }
    let get = |name: &str| {
        let key = format!("{PREFIX}{name}");
        let value = given.iter().find(|(given, _)| *given == key);
        value
            .and_then(|(_, value)| value.clone())
            .ok_or_else(refused)
    };
    Ok(Some(Searchable {
        repository: get(names[0])?,
        snapshot: get(names[1])?,
        snapshot_uuid: get(names[2])?,
        index: get(names[3])?,
    }))
}

impl Searchable {
    /// These settings as a create body and `GET /{index}` hold them, under `index`.
    #[must_use]
    pub fn render(&self) -> [(&'static str, Value); 2] {
        let snapshot = json!({
            "repository": self.repository,
            "snapshot_id": {"name": self.snapshot, "uuid": self.snapshot_uuid},
            "index": {"id": self.index},
        });
        [
            ("store", json!({"type": REMOTE_SNAPSHOT})),
            ("searchable_snapshot", snapshot),
        ]
    }
}

/// What a client who asks for such an index is told.
fn refused() -> IndexError {
    IndexError::illegal_argument(format!(
        "cannot create index with index setting \"{STORE_TYPE}\" set to \"{REMOTE_SNAPSHOT}\". Store type can be set \
         to \"{REMOTE_SNAPSHOT}\" only when restoring a remote snapshot by using \"storage_type\": \"{REMOTE_SNAPSHOT}\""
    ))
}

impl IndexMeta {
    /// This index as a client creates it, who cannot make it one searched from a snapshot.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception`.
    pub fn with_own_store(self) -> Result<Self, IndexError> {
        if self.settings.searchable.is_none() {
            return Ok(self);
        }
        Err(refused())
    }
}

#[cfg(test)]
mod tests;
