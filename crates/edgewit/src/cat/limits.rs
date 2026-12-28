//! How long the largest `_cat` tables may get (ADR 0444): `cat.indices.response.limit.number_of_indices`,
//! `cat.segments.response.limit.number_of_indices` and `cat.shards.response.limit.number_of_shards`.
//! <https://docs.opensearch.org/3.10/api-reference/cat/index/>

use std::sync::atomic::{AtomicU64, Ordering};

use axum::http::StatusCode;
use edgewit_core::{catalog::IndexMeta, engine::Engine};

use crate::error::OpenSearchError;

/// A table with a limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Table {
    Indices,
    Segments,
    Shards,
}

/// Those there are.
pub(crate) const TABLES: [Table; 3] = [Table::Indices, Table::Segments, Table::Shards];

/// This node's limits in the order of [`TABLES`], 0 for none, as `PUT _cluster/settings` last set them.
static LIMITS: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

impl Table {
    /// The setting that has its limit.
    pub(crate) const fn setting(self) -> &'static str {
        match self {
            Self::Indices => "cat.indices.response.limit.number_of_indices",
            Self::Segments => "cat.segments.response.limit.number_of_indices",
            Self::Shards => "cat.shards.response.limit.number_of_shards",
        }
    }

    fn limit(self) -> &'static AtomicU64 {
        &LIMITS[self as usize]
    }

    /// Sets this node's limit from the value of the setting: a number below 1 is none.
    pub(crate) fn set_limit(self, value: &str) {
        self.limit()
            .store(value.parse().unwrap_or(0), Ordering::Relaxed);
    }

    /// Refuses the table for the indices that `expr` names when it would be over this node's limit. One that names a
    /// missing index is left to fail by itself.
    ///
    /// # Errors
    ///
    /// OpenSearch's 429.
    pub(super) fn check(self, engine: &Engine, expr: &str) -> Result<(), OpenSearchError> {
        let limit = self.limit().load(Ordering::Relaxed);
        if limit == 0 {
            return Ok(());
        }
        let catalog = engine.catalog();
        let names = catalog.resolve(expr).unwrap_or_default();
        let metas = names.iter().filter_map(|name| catalog.get(name));
        self.within(limit, metas)
    }

    /// Refuses the table for the indices `metas` when it would be over `limit`.
    fn within(
        self,
        limit: u64,
        metas: impl Iterator<Item = IndexMeta>,
    ) -> Result<(), OpenSearchError> {
        let size = match self {
            Self::Indices | Self::Segments => metas.map(|_| 1).sum::<u64>(),
            Self::Shards => metas
                .map(|meta| u64::from(meta.settings.number_of_shards) * meta.settings.copies())
                .sum(),
        };
        if size <= limit {
            return Ok(());
        }
        let (reason, entity) = match self {
            Self::Indices => ("Too many indices requested.", "INDICES"),
            Self::Segments => ("Segments from too many indices requested.", "INDICES"),
            Self::Shards => ("Too many shards requested.", "SHARDS"),
        };
        let status = StatusCode::TOO_MANY_REQUESTS;
        let kind = "response_limit_breached_exception";
        Err(OpenSearchError::plugin(status, kind, reason.to_owned())
            .with_metadata("response_limit", limit.to_string())
            .with_metadata("limit_entity", entity.to_owned()))
    }
}

#[cfg(test)]
mod tests;
