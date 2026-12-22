//! A shard's primary term (ADR 0105): 1 on a single node; in a cluster, what the cluster state says now.

use std::sync::{Arc, OnceLock};

use crate::error::IndexError;

use super::Shard;

/// Knows the primary term of every shard of a cluster.
pub trait PrimaryTerms: std::fmt::Debug + Send + Sync {
    /// The primary term of shard `number` of index `uuid`.
    fn primary_term(&self, uuid: &str, number: u32) -> u64;

    /// The primary term in which this node holds the primary of shard `number` of index `uuid`; `None` when it does
    /// not hold it.
    fn leads(&self, uuid: &str, number: u32) -> Option<u64>;
}

/// Who knows the terms; no one on a single node. Shared by every shard, those opened before it was set included.
#[derive(Debug, Clone, Default)]
pub struct Terms(Arc<OnceLock<Arc<dyn PrimaryTerms>>>);

impl Terms {
    /// Makes `terms` the source of every shard's term. The first source stays.
    pub fn set(&self, terms: Arc<dyn PrimaryTerms>) {
        let _ = self.0.set(terms);
    }
}

/// The shard's part of [`Terms`]: whom to ask, and the uuid of its index.
#[derive(Debug, Clone, Default)]
pub(super) struct Term {
    terms: Terms,
    pub(super) uuid: String,
}

impl Shard {
    /// This shard, as one of index `uuid` whose primary term `terms` knows.
    #[must_use]
    pub fn with_term(self, uuid: &str, terms: Terms) -> Self {
        Self {
            term: Term {
                terms,
                uuid: uuid.to_owned(),
            },
            ..self
        }
    }

    /// The shard's primary term now, which every document of it shows as its `_primary_term`.
    #[must_use]
    pub fn primary_term(&self) -> u64 {
        self.term
            .terms
            .0
            .get()
            .map_or(1, |terms| terms.primary_term(&self.term.uuid, self.number))
    }

    /// The primary term in which this copy is the primary now (ADR 0052).
    ///
    /// # Errors
    ///
    /// `unavailable_shards_exception` when it is not the primary.
    pub(super) fn leads(&self) -> Result<u64, IndexError> {
        self.term
            .terms
            .0
            .get()
            .map_or(Some(1), |terms| terms.leads(&self.term.uuid, self.number))
            .ok_or_else(|| IndexError {
                reason: format!(
                    "[{}][{}] this node no longer holds the primary",
                    self.term.uuid, self.number
                ),
                ..IndexError::shard_unavailable(&self.term.uuid, self.number)
            })
    }
}
