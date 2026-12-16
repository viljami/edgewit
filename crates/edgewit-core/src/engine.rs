//! Documents across indices (ADR 0006): one [`Shard`] per index, in `<data_dir>/indices/<uuid>/`, next to the
//! [`Catalog`] that defines the indices.
//!
//! Document APIs wait for [`Engine::recover`]: until it ends they get `cluster_block_exception` (spec §3 D3).

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::{
    catalog::{Catalog, IndexMeta},
    error::IndexError,
    rollup::{
        jobs::{Jobs, Status},
        run,
    },
    shard::{Shard, WAL_DIR},
    wal,
};

const INDICES_DIR: &str = "indices";

#[derive(Debug)]
pub struct Engine {
    catalog: Arc<Catalog>,
    indices_dir: PathBuf,
    writer_memory: usize,
    /// Open shards by index uuid.
    shards: RwLock<HashMap<String, Arc<Shard>>>,
    recovered: AtomicBool,
    rollups: Jobs,
    templates: crate::template::Templates,
    ism: crate::ism::store::Store,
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
            recovered: AtomicBool::new(false),
            rollups: Jobs::new(data_dir),
            templates: crate::template::Templates::new(data_dir),
            ism: crate::ism::store::Store::new(data_dir),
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
        fs::create_dir_all(&self.indices_dir)?;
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
        for meta in &known {
            if !wal::has_records(&self.indices_dir.join(&meta.uuid).join(WAL_DIR))? {
                continue;
            }
            self.open_shard(meta).map_err(|err| {
                io::Error::other(format!("index [{}]: {}", meta.name, err.reason))
            })?;
        }
        self.rollups.load()?;
        self.recovered.store(true, Ordering::Release);
        Ok(())
    }

    /// The index named `name` and its shard, for a document API.
    ///
    /// # Errors
    ///
    /// `cluster_block_exception` before recovery ends, `index_not_found_exception` (as document APIs report it) when
    /// there is no such index, or `i_o_exception` when its shard cannot be opened.
    pub fn index(&self, name: &str) -> Result<(IndexMeta, Arc<Shard>), IndexError> {
        if !self.is_recovered() {
            return Err(IndexError::recovering());
        }
        self.exact(&self.catalog.write_index(name)?)
    }

    /// The index a single-document read of `name` goes to: the index itself, or an alias's only index (T-147).
    ///
    /// # Errors
    ///
    /// Those of [`Engine::index`], and `illegal_argument_exception` for an alias with more than one index.
    pub fn read_index(&self, name: &str) -> Result<(IndexMeta, Arc<Shard>), IndexError> {
        if !self.is_recovered() {
            return Err(IndexError::recovering());
        }
        self.exact(&self.catalog.single_index(name)?)
    }

    fn exact(&self, name: &str) -> Result<(IndexMeta, Arc<Shard>), IndexError> {
        let meta = self
            .catalog
            .get(name)
            .ok_or_else(|| IndexError::not_found(name).for_documents())?;
        let shard = self.open_shard(&meta)?;
        Ok((meta, shard))
    }

    /// The targets of a search on `expr`, and the alias filters of those reached only through filtered aliases
    /// ([`Catalog::resolve_filtered`]).
    ///
    /// # Errors
    ///
    /// Those of [`Engine::targets`].
    pub fn search_targets(
        &self,
        expr: &str,
    ) -> Result<(Vec<crate::search::Target>, crate::search::Filters), IndexError> {
        let targets = self.targets(expr)?;
        let (_, filters) = self.catalog.resolve_filtered(expr)?;
        Ok((targets, filters))
    }

    /// Applies `POST /_aliases` actions in one catalog commit (T-147), then removes the documents of the indices a
    /// `remove_index` deleted.
    ///
    /// # Errors
    ///
    /// Those of [`Catalog::update_aliases`]; nothing changes then.
    pub fn update_aliases(&self, actions: &[crate::alias::Action]) -> Result<(), IndexError> {
        let deleted = self.catalog.update_aliases(actions)?;
        self.drop_shards(&deleted);
        Ok(())
    }

    /// The indices `expr` resolves to (like [`Catalog::resolve`]) with their shards, sorted by name, for a search.
    /// An index deleted after the resolution is left out, as if it had been deleted before.
    ///
    /// # Errors
    ///
    /// `cluster_block_exception` before recovery ends, those of [`Catalog::resolve`], or `i_o_exception` when a
    /// shard cannot be opened.
    pub fn targets(&self, expr: &str) -> Result<Vec<crate::search::Target>, IndexError> {
        if !self.is_recovered() {
            return Err(IndexError::recovering());
        }
        let mut names = self.catalog.resolve(expr)?;
        names.sort();
        let mut targets = Vec::with_capacity(names.len());
        for meta in names.iter().filter_map(|name| self.catalog.get(name)) {
            match self.open_shard(&meta) {
                Ok(shard) => targets.push((meta, shard)),
                Err(_) if self.is_deleted(&meta) => {}
                Err(err) => return Err(err),
            }
        }
        Ok(targets)
    }

    /// Resolves `expr` like [`Catalog::resolve`] and refreshes every result (spec §3 D6). Returns the indices. An
    /// index deleted while this runs is left out, as if it had been deleted before.
    ///
    /// # Errors
    ///
    /// `cluster_block_exception` before recovery ends, those of [`Catalog::resolve`], or `i_o_exception`.
    pub fn refresh(&self, expr: &str) -> Result<Vec<IndexMeta>, IndexError> {
        let mut refreshed = Vec::new();
        for (meta, shard) in self.targets(expr)? {
            match shard.refresh() {
                Ok(()) => refreshed.push(meta),
                Err(_) if self.is_deleted(&meta) => {}
                Err(err) => return Err(err.into()),
            }
        }
        Ok(refreshed)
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
        let mut shards = self.write_shards();
        for meta in deleted {
            shards.remove(&meta.uuid);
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
            let Some(shard) = self.read_shards().get(&meta.uuid).cloned() else {
                continue;
            };
            if let Err(err) = shard.refresh_if_due(meta.settings.refresh_every()) {
                tracing::error!("refreshing index [{}] failed: {err}", meta.name);
            }
        }
    }

    /// Deletes the expired documents of every index with `index.data.retention` (ADR 0012), as of `now_ms` (epoch
    /// milliseconds). Returns each index that lost documents, with how many. Does nothing before recovery ends. An
    /// index that fails is logged and skipped: the next sweep tries again.
    pub fn expire(&self, now_ms: i64) -> Vec<(String, u64)> {
        const DAY_MS: i64 = 86_400_000;
        let mut expired = Vec::new();
        if !self.is_recovered() {
            return expired;
        }
        for meta in self.catalog.list() {
            let Some(days) = meta.settings.retention_days else {
                continue;
            };
            let cutoff = now_ms.saturating_sub(i64::from(days) * DAY_MS);
            let result = self
                .open_shard(&meta)
                .map_err(|err| io::Error::other(err.reason))
                .and_then(|shard| shard.expire(meta.settings.timestamp_field(), cutoff));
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

    /// A new index `name` as a create body defines it, with the matching index template under it (T-149). Creates
    /// nothing yet.
    ///
    /// # Errors
    ///
    /// The create body's errors, or `i_o_exception`.
    pub fn new_index(&self, name: &str, body: &[u8]) -> Result<IndexMeta, IndexError> {
        let merged = match self.templates.matching(name)? {
            Some(template) => crate::template::merge(&template, body),
            None => body.to_vec(),
        };
        let crate::create_body::CreateBody {
            settings,
            mappings,
            aliases,
        } = crate::create_body::CreateBody::parse(&merged)?;
        Ok(IndexMeta {
            settings,
            mappings,
            aliases,
            ..IndexMeta::new(name)?
        })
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
        let shard = self.open_shard(&meta)?;
        let docs = shard.searcher().num_docs();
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
        self.catalog.create(meta.clone())?;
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

    /// The rollup jobs (ADR 0013).
    #[must_use]
    pub fn rollups(&self) -> &Jobs {
        &self.rollups
    }

    /// Runs every rollup job due at `now_ms` and records each outcome for `_explain` (ADR 0013). A job that is not
    /// continuous is disabled once it has run, as OpenSearch does; a failed job is disabled until `_start`.
    pub fn run_rollups(&self, now_ms: i64) {
        if !self.is_recovered() {
            return;
        }
        for entry in self.rollups.due(now_ms).unwrap_or_default() {
            let job = &entry.job;
            let from = job
                .continuous
                .then_some(entry.meta.next_window_start)
                .flatten();
            let result = run::run(self, job, from, now_ms);
            if let Err(reason) = &result {
                tracing::warn!("rollup job [{}] failed: {reason}", job.id);
            }
            let recorded = self.rollups.finish_run(&job.id, now_ms, |entry| {
                let meta = &mut entry.meta;
                if meta.metadata_id.is_none() {
                    meta.metadata_id = crate::id::generate().ok();
                }
                match result {
                    Ok(outcome) => {
                        meta.stats.add(outcome.stats);
                        meta.next_window_start = outcome.next_window_start;
                        meta.failure_reason = None;
                        meta.status = Some(if entry.job.continuous {
                            Status::Started
                        } else {
                            Status::Finished
                        });
                    }
                    Err(reason) => {
                        meta.failure_reason = Some(reason);
                        meta.status = Some(Status::Failed);
                    }
                }
                if meta.status != Some(Status::Started) {
                    entry.job.enabled = false;
                    entry.job.enabled_time = None;
                }
            });
            if let Err(err) = recorded {
                tracing::error!("recording rollup job [{}] failed: {}", job.id, err.reason);
            }
        }
    }

    /// Commits every open index (spec §3 D7), so the next start replays nothing. Called once serving has stopped.
    ///
    /// # Errors
    ///
    /// The first index that fails to commit; the others are still committed.
    pub fn commit_all(&self) -> io::Result<()> {
        let mut first_error = None;
        for shard in self.read_shards().values() {
            if let Err(err) = shard.refresh() {
                first_error.get_or_insert(err);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    /// The open shard of `meta`, or opens (and so creates or recovers) it. A shard is opened only while the catalog
    /// still names `meta`, so a concurrent delete cannot leave a directory behind.
    fn open_shard(&self, meta: &IndexMeta) -> Result<Arc<Shard>, IndexError> {
        if let Some(shard) = self.read_shards().get(&meta.uuid) {
            shard.use_mappings(&meta.mappings);
            return Ok(Arc::clone(shard));
        }
        let mut shards = self.write_shards();
        if let Some(shard) = shards.get(&meta.uuid) {
            shard.use_mappings(&meta.mappings);
            return Ok(Arc::clone(shard));
        }
        if self.is_deleted(meta) {
            return Err(IndexError::not_found(&meta.name).for_documents());
        }
        let shard = Arc::new(Shard::open(
            &self.indices_dir.join(&meta.uuid),
            self.writer_memory,
            &meta.mappings,
        )?);
        shards.insert(meta.uuid.clone(), Arc::clone(&shard));
        Ok(shard)
    }

    /// How many shards are open.
    #[cfg(test)]
    fn open_shards(&self) -> usize {
        self.read_shards().len()
    }

    fn read_shards(&self) -> std::sync::RwLockReadGuard<'_, HashMap<String, Arc<Shard>>> {
        self.shards
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn write_shards(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<String, Arc<Shard>>> {
        self.shards
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The bytes of every file under `dir`; what cannot be read counts as nothing.
fn dir_size(dir: &Path) -> u64 {
    fs::read_dir(dir).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .map(|entry| match entry.metadata() {
                Ok(meta) if meta.is_dir() => dir_size(&entry.path()),
                Ok(meta) => meta.len(),
                Err(_) => 0,
            })
            .sum()
    })
}

#[cfg(test)]
mod tests;
