//! What the engine asks of the rest of a cluster (ADR 0022) when the cluster manager runs a job that reaches past
//! its own shards: the size of an index, a rollup's source aggregations and its documents, and publishing the
//! metadata a job changed.

use std::{fmt::Debug, sync::Arc};

use serde_json::{Map, Value};

use super::Engine;
use crate::{catalog::IndexMeta, error::IndexError};

/// The cluster as seen by the engine of the node that runs ISM and rollups.
pub trait Peers: Send + Sync + Debug {
    /// The documents and bytes of `meta`'s primary shards, wherever they are.
    ///
    /// # Errors
    ///
    /// A shard's node cannot be reached.
    fn stats(&self, meta: &IndexMeta) -> Result<(u64, u64), IndexError>;

    /// The `aggregations` of a search of `expr` with `body`, over every shard.
    ///
    /// # Errors
    ///
    /// The search's failure reason.
    fn aggregate(&self, expr: &str, body: &Value) -> Result<Map<String, Value>, String>;

    /// Indexes `docs` (id and source) into `index` and refreshes it.
    ///
    /// # Errors
    ///
    /// The first document's failure reason.
    fn index(&self, index: &str, docs: Vec<(String, Value)>) -> Result<(), String>;

    /// Runs the `_bulk` request `body` (NDJSON) over the cluster and returns its answer, `items` and all.
    ///
    /// # Errors
    ///
    /// The request's failure reason.
    fn bulk(&self, body: String, refresh: bool) -> Result<Value, String>;

    /// Creates index `name` from the create body `body` on the cluster manager, and waits until this node has it.
    ///
    /// # Errors
    ///
    /// The creation's failure reason.
    fn create_index(&self, name: &str, body: Vec<u8>) -> Result<(), String>;

    /// Merges the `PUT /{index}/_mapping` body `body` into index `name` on the cluster manager, and waits until this
    /// node has it.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` when the manager refused the update; `cluster_block_exception` (503) when there is
    /// no manager or the cluster did not commit it, so the client tries again.
    fn put_mapping(&self, name: &str, body: Vec<u8>) -> Result<(), IndexError>;

    /// Has the cluster manager write the metadata files `files` (name and content) and publish them, and waits until
    /// every node has them: a restore's global state (ADR 0067).
    ///
    /// # Errors
    ///
    /// There is no manager, a file cannot be written, or the cluster did not accept them.
    fn put_files(&self, files: &[(String, String)]) -> Result<(), String>;

    /// Publishes this node's metadata to the cluster, after a job changed it.
    ///
    /// # Errors
    ///
    /// The cluster did not accept it.
    fn publish(&self) -> Result<(), String>;
}

impl Engine {
    /// Makes jobs reach the rest of the cluster through `peers`.
    pub fn set_peers(&self, peers: Arc<dyn Peers>) {
        *self
            .peers
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(peers);
    }

    /// The cluster, on a node of one.
    #[must_use]
    pub fn peers(&self) -> Option<Arc<dyn Peers>> {
        self.peers
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}
