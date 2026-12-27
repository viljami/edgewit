//! Documents across indices (ADR 0006): `number_of_shards` [`Shard`]s per index (ADR 0019), next to the [`Catalog`]
//! that defines the indices. Shard 0 lives in `<data_dir>/indices/<uuid>/`, as every index did before multi-shard
//! support, and shard `n` in `<data_dir>/indices/<uuid>/shards/<n>/`. A document's shard is
//! [`routing::shard_of`] its `_id`.
//!
//! Document APIs wait for [`Engine::recover`]: until it ends they get `cluster_block_exception` (spec §3 D3).

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::{
    catalog::{Catalog, IndexMeta, States},
    error::IndexError,
    rollup::jobs::Jobs,
    settings::Level,
    settings::remote_store::check_replication,
    shard::{Shard, WAL_DIR},
    wal,
};

const INDICES_DIR: &str = "indices";
/// The directory of an index's shards after the first, inside the index's directory.
const SHARDS_DIR: &str = "shards";

#[derive(Debug)]
pub struct Engine {
    catalog: Arc<Catalog>,
    indices_dir: PathBuf,
    writer_memory: usize,
    /// Open shards by index uuid and shard number.
    shards: RwLock<HashMap<(String, u32), Arc<Shard>>>,
    gates: gates::Gates,
    recovered: AtomicBool,
    rollups: Jobs,
    sm: crate::sm::store::Policies,
    templates: crate::template::Templates,
    components: crate::template::Templates,
    legacy_templates: crate::template::legacy::LegacyTemplates,
    scripts: crate::scripts::Scripts,
    search_pipelines: crate::search_pipeline::store::Pipelines,
    repositories: crate::snapshot::Repositories,
    ism: crate::ism::store::Store,
    /// In a cluster, the primaries allocated to this node (ADR 0022); `None` on a single node, which holds them all.
    local: RwLock<Option<std::collections::HashSet<(String, u32)>>>,
    /// In a cluster, the replicas allocated to this node: open for the primary's writes only.
    replicas: RwLock<std::collections::HashSet<(String, u32)>>,
    /// In a cluster, where the primaries on this node send their writes.
    replicator: RwLock<Option<Arc<dyn crate::shard::replica::Replicator>>>,
    peers: RwLock<Option<Arc<dyn peers::Peers>>>,
    /// Who sees the writes of this node's primaries (ADR 0076).
    watchers: crate::shard::watch::Watchers,
    /// Who knows the primary terms of the shards (ADR 0105).
    terms: crate::shard::Terms,
}

impl Engine {
    /// An engine over `catalog`, keeping documents under `data_dir`, with a tantivy writer of `writer_memory` bytes
    /// per index. Opens nothing yet: call [`Engine::recover`].
    #[must_use]
    pub fn new(catalog: Arc<Catalog>, data_dir: &Path, writer_memory: usize) -> Self {
        Self {
            catalog,
            indices_dir: data_dir.join(INDICES_DIR),
            writer_memory,
            shards: RwLock::new(HashMap::new()),
            gates: gates::Gates::default(),
            recovered: AtomicBool::new(false),
            rollups: Jobs::new(data_dir),
            sm: crate::sm::store::Policies::new(data_dir),
            templates: crate::template::Templates::new(data_dir),
            components: crate::template::Templates::components(data_dir),
            legacy_templates: crate::template::legacy::LegacyTemplates::new(data_dir),
            scripts: crate::scripts::Scripts::new(data_dir),
            search_pipelines: crate::search_pipeline::store::Pipelines::new(data_dir),
            repositories: crate::snapshot::Repositories::new(data_dir),
            ism: crate::ism::store::Store::new(data_dir),
            local: RwLock::new(None),
            replicas: RwLock::new(std::collections::HashSet::new()),
            replicator: RwLock::new(None),
            peers: RwLock::new(None),
            watchers: crate::shard::watch::Watchers::default(),
            terms: crate::shard::Terms::default(),
        }
    }

    #[must_use]
    pub fn catalog(&self) -> &Arc<Catalog> {
        &self.catalog
    }

    /// Whether recovery has ended, so document APIs are served.
    #[must_use]
    pub fn is_recovered(&self) -> bool {
        self.recovered.load(Ordering::Acquire)
    }

    /// Removes directories of indices the catalog no longer has (a crash between a catalog commit and the cleanup),
    /// then opens every index whose WAL holds records and replays it (D3). Other indices open on first use. Document
    /// APIs are served once this returns `Ok`.
    ///
    /// # Errors
    ///
    /// The first index that cannot be opened, named in the message.
    pub fn recover(&self) -> io::Result<()> {
        crate::atomic_file::create_dir_all(&self.indices_dir)?;
        let known: Vec<IndexMeta> = self.catalog.list();
        for entry in fs::read_dir(&self.indices_dir)? {
            let entry = entry?;
            let name = entry.file_name();
            if !known.iter().any(|meta| name == meta.uuid.as_str()) {
                tracing::warn!(
                    "removing {}: no index has this uuid",
                    entry.path().display()
                );
                fs::remove_dir_all(entry.path())?;
            }
        }
        let mut pending = HashSet::new();
        for meta in &known {
            for number in 0..meta.settings.number_of_shards {
                if self.holds(&meta.uuid, number)
                    && wal::has_records(&self.shard_dir(meta, number).join(WAL_DIR))?
                {
                    pending.insert((meta.uuid.clone(), number));
                }
            }
        }
        let is_pending = |uuid: &str, number| pending.contains(&(uuid.to_owned(), number));
        self.open_together(&known, is_pending);
        for meta in &known {
            for number in (0..meta.settings.number_of_shards).filter(|n| is_pending(&meta.uuid, *n))
            {
                self.open_copy(meta, number).map_err(|err| {
                    let cause = err.detail.as_ref().and_then(|more| more.caused_by.as_ref());
                    let cause = cause.map_or(String::new(), |cause| format!(": {}", cause.reason));
                    io::Error::other(format!(
                        "index [{}] shard [{number}]: {}{cause}",
                        meta.name, err.reason
                    ))
                })?;
            }
        }
        self.rollups.load()?;
        self.sm.load()?;
        self.recovered.store(true, Ordering::Release);
        Ok(())
    }

    /// The index a write to `name` goes to: the index itself, or an alias's write index (T-147).
    ///
    /// # Errors
    ///
    /// `cluster_block_exception` before recovery ends, or `index_not_found_exception` (as document APIs report it)
    /// when there is no such index.
    pub fn index(&self, name: &str) -> Result<IndexMeta, IndexError> {
        if !self.is_recovered() {
            return Err(IndexError::recovering());
        }
        self.exact(&self.catalog.write_index(name)?)
    }

    fn exact(&self, name: &str) -> Result<IndexMeta, IndexError> {
        self.catalog
            .get(name)
            .ok_or_else(|| IndexError::not_found(name).for_documents())
    }

    /// Applies `POST /_aliases` actions in one catalog commit (T-147), then removes the documents of the indices a
    /// `remove_index` deleted.
    ///
    /// # Errors
    ///
    /// Those of [`Catalog::update_aliases`], and `illegal_argument_exception` for an alias with a routing or of a data
    /// stream while a node that does not know it is in the cluster; nothing changes then.
    pub fn update_aliases(&self, actions: &[crate::alias::Action]) -> Result<(), IndexError> {
        self.check_added(actions)?;
        let deleted = self.catalog.update_aliases(actions)?;
        self.drop_shards(&deleted);
        Ok(())
    }

    /// The indices `expr` resolves to (like [`Catalog::resolve`]) with their shards, one target per shard, sorted by
    /// index name and shard number, for a search. An index deleted after the resolution is left out, as if it had
    /// been deleted before.
    ///
    /// # Errors
    ///
    /// `cluster_block_exception` before recovery ends, those of [`Catalog::resolve`], or `i_o_exception` when a
    /// shard cannot be opened.
    pub fn targets(&self, expr: &str) -> Result<Vec<crate::search::Target>, IndexError> {
        self.targets_where(expr, |uuid, number| self.is_local(uuid, number))
    }

    /// The open indices `expr` resolves to, sorted by name.
    ///
    /// # Errors
    ///
    /// `cluster_block_exception` before recovery ends, those of [`Catalog::resolve`], or `index_closed_exception` for
    /// a closed index that `expr` names or asks for with `expand_wildcards`; one that a pattern reaches otherwise is
    /// left out, as OpenSearch does. `illegal_argument_exception` when a pattern asks for closed indices only.
    fn open_indices(&self, expr: &str) -> Result<Vec<IndexMeta>, IndexError> {
        if !self.is_recovered() {
            return Err(IndexError::recovering());
        }
        if expr
            .split(',')
            .any(|part| States::of(part) == Some(States::CLOSED))
        {
            return Err(IndexError::illegal_argument(
                "To expand [CLOSE] wildcard, please set forbid_closed_indices to `false`",
            ));
        }
        let mut names = self.catalog.resolve(expr)?;
        names.sort();
        let mut open = Vec::with_capacity(names.len());
        for meta in names.iter().filter_map(|name| self.catalog.get(name)) {
            if !meta.closed {
                open.push(meta);
            } else if expr.split(',').any(|part| meta.is_named(part)) || meta.asked_for_closed(expr)
            {
                return Err(IndexError::closed(&meta.name, &meta.uuid));
            }
        }
        Ok(open)
    }

    /// As [`Engine::targets`], with the copies this node holds of the shards `keep` names (index uuid, number).
    pub(super) fn targets_where(
        &self,
        expr: &str,
        keep: impl Fn(&str, u32) -> bool,
    ) -> Result<Vec<crate::search::Target>, IndexError> {
        let indices = self.open_indices(expr)?;
        self.open_together(&indices, &keep);
        let mut targets = Vec::new();
        for meta in indices {
            for number in (0..meta.settings.number_of_shards).filter(|n| keep(&meta.uuid, *n)) {
                match self.open_copy(&meta, number) {
                    Ok(shard) => targets.push((meta.clone(), shard)),
                    Err(_) if self.is_deleted(&meta) => break,
                    Err(err) => return Err(err),
                }
            }
        }
        Ok(targets)
    }

    /// The shards of `meta` this node answers for that have files. One never written to or searched has none yet and
    /// stays without them: making them takes several disk syncs a shard, so listing many new
    /// indices would wait for the disk.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::targets`].
    pub fn written(&self, meta: &IndexMeta) -> Result<Vec<crate::search::Target>, IndexError> {
        self.targets_where(&meta.name, |uuid, number| {
            self.is_local(uuid, number) && self.shard_dir(meta, number).join(WAL_DIR).exists()
        })
    }

    /// Whether the index `meta` describes is gone: deleted, or deleted and created again under a new uuid.
    fn is_deleted(&self, meta: &IndexMeta) -> bool {
        self.catalog
            .get(&meta.name)
            .is_none_or(|now| now.uuid != meta.uuid)
    }

    /// Deletes the indices `expr` resolves to (ADR 0005), then their documents. Returns the deleted names.
    ///
    /// # Errors
    ///
    /// Those of [`Catalog::delete_resolved`]; nothing is deleted then.
    pub fn delete_indices(&self, expr: &str) -> Result<Vec<String>, IndexError> {
        let deleted = self.catalog.delete_resolved(expr)?;
        self.drop_shards(&deleted);
        Ok(deleted.into_iter().map(|meta| meta.name).collect())
    }

    /// Closes the shards of `deleted` indices and removes their directories.
    fn drop_shards(&self, deleted: &[IndexMeta]) {
        for meta in deleted {
            let _gate = self.gates.of(&meta.uuid);
            self.leave_repositories(&meta.uuid, Some(meta));
            self.write_shards()
                .retain(|(uuid, _), _| *uuid != meta.uuid);
            let dir = self.indices_dir.join(&meta.uuid);
            if let Err(err) = fs::remove_dir_all(&dir)
                && err.kind() != io::ErrorKind::NotFound
            {
                // The catalog no longer names it, so the next start removes it.
                tracing::warn!("cannot remove {}: {err}", dir.display());
            }
        }
    }

    /// Refreshes every open index whose `refresh_interval` has passed since its last refresh (the scheduler tick).
    pub fn refresh_due(&self) {
        for meta in self.catalog.list() {
            for number in 0..meta.settings.number_of_shards {
                let Some(shard) = self
                    .read_shards()
                    .get(&(meta.uuid.clone(), number))
                    .cloned()
                else {
                    continue;
                };
                if let Err(err) = shard.refresh_if_due(meta.settings.refresh_every()) {
                    tracing::error!(
                        "refreshing index [{}] shard [{number}] failed: {err}",
                        meta.name
                    );
                }
            }
        }
    }

    /// Deletes the expired documents of every index with `index.data.retention` (ADR 0012), as of `now_ms` (epoch
    /// milliseconds), unless a block keeps them. Returns each index that lost documents, with how many. Does nothing
    /// before recovery ends. An index that fails is logged and skipped: the next sweep tries again.
    pub fn expire(&self, now_ms: i64) -> Vec<(String, u64)> {
        const DAY_MS: i64 = 86_400_000;
        let mut expired = Vec::new();
        if !self.is_recovered() {
            return expired;
        }
        for meta in self.catalog.list() {
            let blocked = meta.settings.allow(&meta.name, Level::Delete).is_err();
            let Some(days) = (meta.settings.retention_days).filter(|_| !meta.closed && !blocked)
            else {
                continue;
            };
            let cutoff = now_ms.saturating_sub(i64::from(days) * DAY_MS);
            // Replicas expire too: expiry takes no WAL record, so each copy sweeps its own documents.
            let local = (0..meta.settings.number_of_shards)
                .filter(|n| self.is_local(&meta.uuid, *n) || self.is_replica(&meta.uuid, *n));
            let result = local.into_iter().try_fold(0, |sum, number| {
                self.open_copy(&meta, number)
                    .map_err(|err| io::Error::other(err.reason))
                    .and_then(|shard| shard.expire(meta.settings.timestamp_field(), cutoff))
                    .map(|n| sum + n)
            });
            match result {
                Ok(0) => {}
                Ok(n) => expired.push((meta.name, n)),
                Err(_) if self.is_deleted(&meta) => {}
                Err(err) => {
                    tracing::error!("expiring documents of index [{}] failed: {err}", meta.name);
                }
            }
        }
        expired
    }

    /// A new index `name` as a create body defines it, with the matching index templates under it (T-149). Creates
    /// nothing yet.
    ///
    /// # Errors
    ///
    /// The create body's errors, `illegal_argument_exception` when the template makes data streams, or `i_o_exception`.
    pub fn new_index(&self, name: &str, body: &[u8]) -> Result<IndexMeta, IndexError> {
        let merged = self.templated(name, body)?;
        if self.catalog.remote().is_some() {
            check_replication(&merged)?;
        }
        index_from(name, &merged)?.with_own_store()
    }

    /// Index `name`'s creation date (epoch milliseconds), its searchable document count and its size on disk in
    /// bytes, for rollover conditions and ISM transitions.
    ///
    /// # Errors
    ///
    /// `index_not_found_exception`, or `i_o_exception` when its shard cannot be opened.
    pub fn stats_of(&self, name: &str) -> Result<(u64, u64, u64), IndexError> {
        let meta = self
            .catalog
            .get(name)
            .ok_or_else(|| IndexError::not_found(name))?;
        if let Some(peers) = self.peers() {
            let (docs, bytes) = peers.stats(&meta)?;
            return Ok((meta.creation_date, docs, bytes));
        }
        let mut docs = 0;
        for number in 0..meta.settings.number_of_shards {
            docs += self.open_shard(&meta, number)?.searcher().num_docs();
        }
        Ok((
            meta.creation_date,
            docs,
            dir_size(&self.indices_dir.join(&meta.uuid)),
        ))
    }

    /// The ISM policies and managed indices (T-151).
    #[must_use]
    pub fn ism(&self) -> &crate::ism::store::Store {
        &self.ism
    }

    /// Creates `meta` and puts it under the ISM policy whose `ism_template` matches it (T-151).
    ///
    /// # Errors
    ///
    /// Those of [`Catalog::create`]; a failure to attach a policy is not one, the index exists by then.
    pub fn create_index(&self, meta: &IndexMeta) -> Result<(), IndexError> {
        self.catalog.create(self.placed(meta)?)?;
        if let Err(err) = self.ism.on_created(meta) {
            tracing::warn!(
                "index [{}]: no ISM policy attached: {}",
                meta.name,
                err.reason
            );
        }
        Ok(())
    }

    /// The index templates (T-149).
    #[must_use]
    pub fn templates(&self) -> &crate::template::Templates {
        &self.templates
    }

    /// The component templates.
    #[must_use]
    pub fn component_templates(&self) -> &crate::template::Templates {
        &self.components
    }

    /// The snapshot repositories (ADR 0025).
    #[must_use]
    pub fn repositories(&self) -> &crate::snapshot::Repositories {
        &self.repositories
    }

    /// The snapshot management policies (ADR 0072).
    #[must_use]
    pub fn sm(&self) -> &crate::sm::store::Policies {
        &self.sm
    }

    /// The rollup jobs (ADR 0013).
    #[must_use]
    pub fn rollups(&self) -> &Jobs {
        &self.rollups
    }
}

mod changes;
mod cluster;
pub mod copies;
mod data_streams;
mod documents;
pub mod peers;
pub(crate) mod remote;
mod search_targets;
mod searchable;
mod segments;
mod shards;
mod templated;
pub(crate) use cluster::dir_size;
mod dynamic;
mod gates;
mod jobs;
mod maintenance;
mod vectors;
/// A new index `name` as the create body `body` defines it, the matching template's part included or not.
///
/// # Errors
///
/// Those of [`crate::create_body::CreateBody::parse`], [`IndexMeta::new`], [`crate::settings::placement::check`] and
/// [`crate::kept_order::check`].
pub fn index_from(name: &str, body: &[u8]) -> Result<IndexMeta, IndexError> {
    let crate::create_body::CreateBody {
        settings,
        mappings,
        aliases,
    } = crate::create_body::CreateBody::parse(body)?;
    let meta = IndexMeta {
        settings,
        mappings,
        aliases,
        ..IndexMeta::new(name)?
    };
    crate::settings::placement::check(&meta)?;
    crate::kept_order::check(&meta.mappings.order, &meta.mappings, name)?;
    Ok(meta)
}

#[cfg(test)]
mod tests;
