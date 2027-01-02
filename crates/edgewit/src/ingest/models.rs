//! Asks models for the processors of ingest pipelines (ADR 0341), from the blocking thread that the pipelines run on.

use std::{fmt, sync::Arc};

use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    ingest::{models::Models, processor::Target},
};
use edgewit_neural_stats::usage::Usage;
use edgewit_security::Subject;
use serde_json::{Map, Value};
use tokio::runtime::Handle;

use crate::{ml::asked, node::Node, nodes::neural_stats::Counter};

/// Whether a document goes through what its index itself asks for, besides its pipelines.
pub const SYSTEM_PIPELINE: &str = "cluster.ingest.system_pipeline_enabled";

/// The models that a node knows.
#[derive(Clone)]
pub(crate) struct Asker(pub Arc<Node>);

impl fmt::Debug for Asker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Asker")
    }
}

impl Asker {
    /// Whether texts of `semantic` fields are embedded.
    pub(super) fn embeds(&self) -> bool {
        self.0.settings.is_on(SYSTEM_PIPELINE)
    }

    /// Counts the processors that are `used`.
    pub(super) fn count(&self, used: &[Usage]) {
        Counter::of(&self.0).add(used);
    }

    /// Asks what `models` waits for, as `caller` when security is on. What goes wrong is the answer of the texts that it
    /// went wrong for.
    pub(super) fn ask(&self, models: &mut Models, caller: Option<&Subject>) {
        match Handle::try_current() {
            Ok(handle) => handle.block_on(asked::ask(&self.0, models, caller)),
            Err(none) => {
                let failed = IndexError::of(ErrorKind::IllegalStateException, none.to_string());
                for request in models.requests() {
                    models.answer(request, Err(failed.clone()));
                }
            }
        }
    }
}

/// The indices of this node, for processors.
pub(super) struct Indices<'a>(pub &'a Engine);

impl Target for Indices<'_> {
    /// `None` too for a document that another node has: its texts are embedded again.
    fn stored(&self, index: &str, id: &str, routing: Option<&str>) -> Option<Map<String, Value>> {
        let (_, shard) = self.0.read_index_routed(index, id, routing).ok()?;
        let stored = shard.get(id).ok()??;
        serde_json::from_str(&stored.source).ok()
    }

    fn by_number(&self, index: &str) -> Vec<String> {
        super::apply::new_or_known(self.0, index)
            .map(|meta| meta.mappings.by_number())
            .unwrap_or_default()
    }

    fn max_tokens(&self, index: &str) -> usize {
        super::apply::settings_for(self.0, index)
            .unwrap_or_default()
            .max_tokens()
    }
}
