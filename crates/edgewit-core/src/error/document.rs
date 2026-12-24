//! Errors of one document.

use super::{ErrorKind, IndexError};

impl IndexError {
    /// `_create` of an id that exists.
    #[must_use]
    pub fn document_exists(id: &str, version: u64, index: &str, index_uuid: &str) -> Self {
        Self::of_document(
            ErrorKind::VersionConflictEngineException,
            format!(
                "[{id}]: version conflict, document already exists (current version [{version}])"
            ),
            index,
            index_uuid,
        )
    }

    /// `_update` of a missing document without an upsert.
    #[must_use]
    pub fn document_missing(id: &str, index: &str, index_uuid: &str) -> Self {
        Self::of_document(
            ErrorKind::DocumentMissingException,
            format!("[{id}]: document missing"),
            index,
            index_uuid,
        )
    }

    /// A write or read of document `id` in `index`, whose `_routing` is required, without a `routing` (ADR 0097).
    #[must_use]
    pub fn routing_missing(index: &str, id: &str) -> Self {
        Self {
            index: Some(index.to_owned()),
            index_uuid: Some("_na_".to_owned()),
            ..Self::of_kind(
                ErrorKind::RoutingMissingException,
                format!("routing is required for [{index}]/[{id}]"),
            )
        }
    }
}
