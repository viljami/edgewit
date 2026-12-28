//! The index that operations of one request write to, looked up once for all of them.

use std::sync::Arc;

use crate::{
    catalog::IndexMeta, document::spread, engine::Engine, error::IndexError,
    routing::document_shard, shard::Shard,
};

pub(super) struct Target {
    /// Shared, not copied, by every operation on the index: its mappings can be large.
    pub meta: Arc<IndexMeta>,
    /// Whether no document is too much for its mappings.
    pub takes_all: bool,
    /// The shards that operations went to so far. To open one compares all of the mappings with those it has.
    shards: Vec<Arc<Shard>>,
}

impl Target {
    pub fn new(meta: IndexMeta) -> Self {
        Self {
            takes_all: spread::takes_all(spread::most(&meta.mappings)),
            meta: Arc::new(meta),
            shards: Vec::new(),
        }
    }

    /// The shard of document `id` with custom `routing`.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::shard_routed`].
    pub fn shard(
        &mut self,
        engine: &Engine,
        id: &str,
        routing: Option<&str>,
    ) -> Result<Arc<Shard>, IndexError> {
        let number = document_shard(&self.meta, id, routing)?;
        if let Some(shard) = self.shards.iter().find(|shard| shard.number() == number) {
            return Ok(Arc::clone(shard));
        }
        let shard = engine.shard_routed(&self.meta, id, routing)?;
        self.shards.push(Arc::clone(&shard));
        Ok(shard)
    }
}
