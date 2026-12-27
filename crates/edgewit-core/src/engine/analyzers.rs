//! `_plugins/_refresh_search_analyzers`: the updateable analyzers of open indices read their files again (ADR 0397).

use super::{
    Engine,
    copies::{FailedCopy, Ran},
};
use crate::error::{ErrorKind, IndexError};

impl Engine {
    /// Refreshes the updateable analyzers of the indices that `expr` names, and counts the copies this node holds of them.
    /// An index whose files cannot be read keeps the analyzers it has.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::open_indices`]. An index that fails is in [`Ran::failed`] with each of its copies here.
    pub fn refresh_analyzers(&self, expr: &str) -> Result<Ran, IndexError> {
        let mut ran = Ran::default();
        for meta in self.open_indices(expr)? {
            let shards = 0..meta.settings.number_of_shards;
            let held = shards.filter(|shard| self.holds(&meta.uuid, *shard));
            match self.catalog.refresh_analyzers(&meta.name) {
                Ok(meta) => {
                    ran.done += held.map(|_| 1).sum::<u64>();
                    ran.indices.push(meta);
                }
                Err(error) if error.kind == ErrorKind::IndexNotFoundException => {}
                Err(error) => {
                    let error = first(error);
                    ran.failed.extend(held.map(|shard| FailedCopy {
                        index: meta.name.clone(),
                        shard,
                        error: error.clone(),
                    }));
                    ran.indices.push(meta.clone());
                }
            }
        }
        Ok(ran)
    }
}

/// Why the first analyzer cannot be built, which is all that OpenSearch says of a refresh.
fn first(mut error: IndexError) -> IndexError {
    let detail = error.detail.as_mut();
    let cause = detail
        .and_then(|detail| detail.suppressed.first_mut())
        .and_then(|first| first.detail.as_mut()?.caused_by.take());
    cause.unwrap_or(error)
}

#[cfg(test)]
mod tests;
