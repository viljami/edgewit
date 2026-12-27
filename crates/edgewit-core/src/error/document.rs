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

    /// `_update` of a document in an index whose mappings turn `_source` off (ADR 0365).
    #[must_use]
    pub fn source_missing(id: &str, index: &str, index_uuid: &str) -> Self {
        Self::of_document(
            ErrorKind::DocumentSourceMissingException,
            format!("[{id}]: document source missing"),
            index,
            index_uuid,
        )
    }

    /// A copy or a rewrite of document `id` in such an index.
    #[must_use]
    pub fn no_source(index: &str, id: &str) -> Self {
        Self::illegal_argument(format!("[{index}][{id}] didn't store _source"))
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
