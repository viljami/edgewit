//! What the engine asks of the rest of a cluster (ADR 0022) when the cluster manager runs a job that reaches past
//! its own shards: the size of an index, a rollup's source aggregations and its documents, and publishing the
//! metadata a job changed.

use std::{fmt::Debug, sync::Arc};

use serde_json::{Map, Value};

use super::Engine;
use crate::{
    alias::{Action, Alias},
    catalog::IndexMeta,
    data_stream::aliases,
    error::IndexError,
    ism::{self, Condition, Policy},
    mapping::Unindexed,
    progress::Progress,
    search::{self, Target, request},
    settings::{blocks, placement, search as search_copies},
};

/// A release whose nodes all find a `keyword` that has no term (ADR 0231).
const COLUMNS_ALONE: (u64, u64) = (14, 6);

/// The cluster as seen by the engine of the node that runs ISM and rollups.
pub trait Peers: Send + Sync + Debug {
    /// The documents and bytes of `meta`'s primary shards, wherever they are. A primary that is away counts nothing, as
    /// in OpenSearch: an index that lost one can still be rolled over.
    ///
    /// # Errors
    ///
    /// The shards' sizes cannot be read.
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

    /// Runs the `_bulk` request `body` (NDJSON) over the cluster and returns its answer, `items` and all. With
    /// `ingested`, no ingest pipeline runs: the caller ran them, or wants none.
    ///
    /// # Errors
    ///
    /// The request's failure reason.
    fn bulk(&self, body: String, refresh: bool, ingested: bool) -> Result<Value, String>;

    /// Creates index `name` from the create body `body` on the cluster manager, and waits until this node has it. With
    /// `as_is`, no index template adds to the body.
    ///
    /// # Errors
    ///
    /// The creation's failure reason.
    fn create_index(&self, name: &str, body: Vec<u8>, as_is: bool) -> Result<(), String>;

    /// Copies every document of index `source` into index `target` and refreshes it (ADR 0151). One that `target` has
    /// already stays as it is.
    ///
    /// # Errors
    ///
    /// A document cannot be read or written, a shard of `source` is away, or `progress` is cancelled.
    fn copy(&self, source: &str, target: &str, progress: &Progress) -> Result<(), IndexError>;

    /// Deletes index `name` on the cluster manager, and waits until this node knows.
    ///
    /// # Errors
    ///
    /// Those of [`Peers::put_mapping`].
    fn delete_index(&self, name: &str) -> Result<(), IndexError>;

    /// Has the cluster manager make a data stream `name` of restored indices, as `body` says, and waits until this node
    /// has it.
    ///
    /// # Errors
    ///
    /// The refusal's reason.
    fn adopt_stream(&self, name: &str, body: Vec<u8>) -> Result<(), String>;

    /// Merges the `PUT /{index}/_mapping` body `body` into index `name` on the cluster manager, and waits until this
    /// node has it.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` when the manager refused the update; `cluster_block_exception` (503) when there is
    /// no manager or the cluster did not commit it, so the client tries again.
    fn put_mapping(&self, name: &str, body: Vec<u8>) -> Result<(), IndexError>;

    /// Changes the settings of index `name` by the `PUT /{index}/_settings` body `body`, as [`Peers::put_mapping`].
    ///
    /// # Errors
    ///
    /// Those of [`Peers::put_mapping`].
    fn put_settings(&self, name: &str, body: Vec<u8>) -> Result<(), IndexError>;

    /// Has the cluster manager write the metadata files `files` (name and content) and publish them, and waits until
    /// every node has them: a restore's global state (ADR 0067).
    ///
    /// # Errors
    ///
    /// There is no manager, a file cannot be written, or the cluster did not accept them.
    fn put_files(&self, files: &[(String, String)]) -> Result<(), String>;

    /// Whether every node has what version `since` (major, minor) added.
    fn all_have(&self, since: (u64, u64)) -> bool;

    /// Runs `change`, which changes this node's metadata, while nothing else changes it, and publishes the result. The
    /// node does not follow the cluster state meanwhile, so `change` must not wait for another node.
    ///
    /// # Errors
    ///
    /// That of `change`, or the cluster did not accept it.
    fn change(&self, change: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String>;
}

/// The `aggregations` of the aggregation-only search `body` of `expr`: over the cluster of `peers`, else over
/// `targets`, the shards of `expr` on this node.
///
/// # Errors
///
/// The search's failure reason.
pub(crate) fn aggregate(
    peers: Option<&dyn Peers>,
    expr: &str,
    targets: &[Target],
    body: &Value,
) -> Result<Value, String> {
    if let Some(peers) = peers {
        return peers.aggregate(expr, body).map(Value::Object);
    }
    let bytes = body.to_string();
    let node = request::body(bytes.as_bytes()).map_err(|err| err.reason)?;
    let request = request::search(node.as_ref(), None, None).map_err(|err| err.reason)?;
    let result = search::search(targets, &request).map_err(|err| err.failure().to_owned())?;
    Ok(Value::Object(result.aggregations.unwrap_or_default()))
}

/// Runs `run`, which changes this node's metadata: published to the cluster of `peers`, when there is one.
///
/// # Errors
///
/// That of `run`, or the cluster did not accept the change.
pub(crate) fn change(
    peers: Option<&dyn Peers>,
    run: &mut dyn FnMut() -> Result<(), String>,
) -> Result<(), String> {
    match peers {
        Some(peers) => peers.change(run),
        None => run(),
    }
}

impl Engine {
    /// Makes jobs reach the rest of the cluster through `peers`.
    pub fn set_peers(&self, peers: Arc<dyn Peers>) {
        *self
            .peers
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(peers);
    }

    /// The new index `meta` as every node of the cluster places its documents: nodes from before
    /// [`placement::SINCE`] know the default only. While a node from before [`COLUMNS_ALONE`] is in it, every `keyword`
    /// has terms, which that node looks for.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a partitioned index, or an alias with a routing, while such a node is in the cluster.
    pub(super) fn placed(&self, meta: &IndexMeta) -> Result<IndexMeta, IndexError> {
        self.check_routed(meta.aliases.values())?;
        self.check_blocking(meta.settings.blocks.any())?;
        self.check_searching(meta.settings.number_of_search_replicas() > 0)?;
        let mut meta = meta.clone();
        let peers = self.peers();
        if peers.is_none_or(|peers| peers.all_have(COLUMNS_ALONE)) {
            meta.mappings.unindexed = Unindexed::Columns;
        }
        if self.all_place() {
            return Ok(meta);
        }
        if meta.settings.routing_partition_size.is_some() {
            return Err(too_old("[index.routing_partition_size]", placement::SINCE));
        }
        meta.settings.routing_shards = None;
        Ok(meta)
    }

    /// Whether every node knows how placement settings and alias routing place documents.
    fn all_place(&self) -> bool {
        self.peers()
            .is_none_or(|peers| peers.all_have(placement::SINCE))
    }

    /// Checks that every node of the cluster applies the routing of `aliases`: an older node would write their
    /// documents to other shards.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for one with a routing while such a node is in the cluster.
    fn check_routed<'a>(
        &self,
        aliases: impl IntoIterator<Item = &'a Alias>,
    ) -> Result<(), IndexError> {
        if aliases.into_iter().any(Alias::is_routed) && !self.all_place() {
            return Err(too_old("the routing of an alias", placement::SINCE));
        }
        Ok(())
    }

    /// Checks that every node of the cluster knows the aliases `actions` add: an older one would write to other shards
    /// for a routing, and not hand the alias of a data stream on when that is rolled over.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` while such a node is in the cluster.
    pub(super) fn check_added(&self, actions: &[Action]) -> Result<(), IndexError> {
        for action in actions {
            if let Action::Add { alias, .. } = action {
                self.check_routed([alias])?;
            }
        }
        let older = |peers: Arc<dyn Peers>| !peers.all_have(aliases::SINCE);
        if self.peers().is_some_and(older) && self.catalog.gives_streams_aliases(actions)? {
            return Err(too_old("an alias of a data stream", aliases::SINCE));
        }
        Ok(())
    }

    /// Checks that every node of the cluster knows the index blocks, when a request turns one `on`: an older node
    /// would go on writing or reading.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` while such a node is in the cluster.
    pub fn check_blocking(&self, on: bool) -> Result<(), IndexError> {
        let older = |peers: Arc<dyn Peers>| !peers.all_have(blocks::SINCE);
        if on && self.peers().is_some_and(older) {
            return Err(too_old("[index.blocks.*]", blocks::SINCE));
        }
        Ok(())
    }

    /// Checks that every node of the cluster knows copies that only search, when a request asks for them (`on`).
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` while an older node is in the cluster.
    pub fn check_searching(&self, on: bool) -> Result<(), IndexError> {
        let older = |peers: Arc<dyn Peers>| !peers.all_have(search_copies::SINCE);
        if on && self.peers().is_some_and(older) {
            return Err(too_old(
                "[index.number_of_search_replicas]",
                search_copies::SINCE,
            ));
        }
        Ok(())
    }

    /// Checks that every node of the cluster knows what the ISM request `what` leaves in the entry of an index.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` while an older node is in the cluster.
    pub fn check_ism(&self, what: &str) -> Result<(), IndexError> {
        self.check_since(what, ism::condition::SINCE)
    }

    /// Checks that every node of the cluster is of release `since` or later, which `what` needs.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` while an older node is in the cluster.
    pub fn check_since(&self, what: &str, since: (u64, u64)) -> Result<(), IndexError> {
        if self.peers().is_some_and(|peers| !peers.all_have(since)) {
            return Err(too_old(what, since));
        }
        Ok(())
    }

    /// Checks that every node of the cluster can read `policy`: an older one knows only some of the ISM actions and
    /// conditions.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for another one while such a node is in the cluster.
    pub fn check_policy(&self, policy: &Policy) -> Result<(), IndexError> {
        let Some(peers) = self.peers() else {
            return Ok(());
        };
        for action in policy.states.iter().flat_map(|state| &state.actions) {
            if let Some(since) = action.kind.since()
                && !peers.all_have(since)
            {
                let what = format!("the ISM action [{}]", action.name());
                return Err(too_old(&what, since));
            }
        }
        let transitions = policy.states.iter().flat_map(|state| &state.transitions);
        let conditions = transitions.filter_map(|transition| transition.conditions.as_ref());
        for (name, since) in conditions.filter_map(Condition::since) {
            if !peers.all_have(since) {
                let what = format!("the ISM condition [{name}]");
                return Err(too_old(&what, since));
            }
        }
        if policy.error_notification.is_some() && !peers.all_have(ism::condition::SINCE) {
            return Err(too_old("[error_notification]", ism::condition::SINCE));
        }
        Ok(())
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

/// The refusal of `what` while a node from before release `major`.`minor` is in the cluster.
fn too_old(what: &str, (major, minor): (u64, u64)) -> IndexError {
    IndexError::illegal_argument(format!(
        "{what} needs every node of the cluster to run Edgewit {major}.{minor} or later"
    ))
}

#[cfg(test)]
mod tests;
