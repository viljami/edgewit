//! Which index and shard a single document lives in: by its `_id`, or by a custom `routing` (ADR 0019, ADR 0097).

use crate::settings::Level;
use std::sync::Arc;

use super::Engine;
use crate::{alias::routing::of_document, catalog::IndexMeta, error::IndexError, shard::Shard};

impl Engine {
    /// The index named `name` and the shard document `id` lives in, for a document write.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::index`], or `i_o_exception` when the shard cannot be opened.
    pub fn index_for(&self, name: &str, id: &str) -> Result<(IndexMeta, Arc<Shard>), IndexError> {
        self.index_routed(name, id, None)
    }

    /// [`Engine::index_for`] with a custom `routing`, else that of the alias `name` ([`of_document`], ADR 0097).
    ///
    /// # Errors
    ///
    /// Those of [`Engine::index_for`] and [`Engine::shard_routed`].
    pub fn index_routed(
        &self,
        name: &str,
        id: &str,
        routing: Option<&str>,
    ) -> Result<(IndexMeta, Arc<Shard>), IndexError> {
        let meta = self.index(name)?;
        let routing = of_document(&meta, name, routing)?;
        let shard = self.shard_routed(&meta, id, routing.as_deref())?;
        Ok((meta, shard))
    }

    /// The index a single-document read of `name` goes to, the index itself or an alias's only index (T-147), and
    /// the shard document `id` lives in.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::index_for`], and `illegal_argument_exception` for an alias with more than one index.
    pub fn read_index_for(
        &self,
        name: &str,
        id: &str,
    ) -> Result<(IndexMeta, Arc<Shard>), IndexError> {
        self.read_index_routed(name, id, None)
    }

    /// [`Engine::read_index_for`] with a custom `routing`, else that of the alias `name` ([`of_document`], ADR 0097).
    ///
    /// # Errors
    ///
    /// Those of [`Engine::read_index_for`] and [`Engine::shard_routed`].
    pub fn read_index_routed(
        &self,
        name: &str,
        id: &str,
        routing: Option<&str>,
    ) -> Result<(IndexMeta, Arc<Shard>), IndexError> {
        if !self.is_recovered() {
            return Err(IndexError::recovering());
        }
        let meta = self.exact(&self.catalog.single_index(name)?)?;
        meta.settings.allow(&meta.name, Level::Read)?;
        let routing = of_document(&meta, name, routing)?;
        let shard = self.shard_routed(&meta, id, routing.as_deref())?;
        Ok((meta, shard))
    }

    /// The shard of `meta` that document `id` lives in (ADR 0019).
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the shard cannot be opened.
    pub fn shard_for(&self, meta: &IndexMeta, id: &str) -> Result<Arc<Shard>, IndexError> {
        self.shard_routed(meta, id, None)
    }

    /// The shard of `meta` that document `id` with custom `routing` lives in (ADR 0097): the routing's, else the
    /// id's.
    ///
    /// # Errors
    ///
    /// `routing_missing_exception` when the index requires a routing and none is given, and those of
    /// [`Engine::shard_for`].
    pub fn shard_routed(
        &self,
        meta: &IndexMeta,
        id: &str,
        routing: Option<&str>,
    ) -> Result<Arc<Shard>, IndexError> {
        let number = crate::routing::document_shard(meta, id, routing)?;
        self.open_shard(meta, number)
    }
}
