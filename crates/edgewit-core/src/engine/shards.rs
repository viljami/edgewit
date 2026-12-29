//! Opening shards: a node's primaries for any request, and in a cluster its replicas for the primary's writes only
//! (ADR 0022).

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::PathBuf,
    sync::Arc,
};

use super::{Engine, SHARDS_DIR};
use crate::{
    catalog::IndexMeta,
    error::IndexError,
    shard::{
        Checkpoint, PrimaryTerms, Repair, Shard, Source,
        replica::{Replication, Replicator},
        watch::{Watch, Watcher},
    },
    wal::Record,
};

impl Engine {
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

    /// Where shard `number` of `meta` keeps its files.
    pub(super) fn shard_dir(&self, meta: &IndexMeta, number: u32) -> PathBuf {
        let index_dir = self.indices_dir.join(&meta.uuid);
        if number == 0 {
            index_dir
        } else {
            index_dir.join(SHARDS_DIR).join(number.to_string())
        }
    }

    /// Shard `number` of `meta` for a request: only a primary of this node in a cluster. Opens (and so creates or
    /// recovers) it when needed.
    pub(super) fn open_shard(
        &self,
        meta: &IndexMeta,
        number: u32,
    ) -> Result<Arc<Shard>, IndexError> {
        self.open_held(meta, number, |engine| engine.is_local(&meta.uuid, number))
    }

    /// Shard `number` of `meta`, open, or opens it. A shard is opened only while the catalog still names `meta`, so a
    /// concurrent delete cannot leave a directory behind.
    pub(super) fn open_copy(
        &self,
        meta: &IndexMeta,
        number: u32,
    ) -> Result<Arc<Shard>, IndexError> {
        self.open_held(meta, number, |_| true)
    }

    /// As [`Engine::open_copy`], while `held` says this node holds the copy. `held` is asked again behind the gate
    /// that [`Engine::drop_copy`] takes, so a copy the cluster just gave away is never recreated while its files go.
    fn open_held(
        &self,
        meta: &IndexMeta,
        number: u32,
        held: impl Fn(&Self) -> bool,
    ) -> Result<Arc<Shard>, IndexError> {
        if meta.closed {
            return Err(IndexError::closed(&meta.name, &meta.uuid));
        }
        if !held(self) {
            return Err(IndexError::shard_unavailable(&meta.name, number));
        }
        meta.mappings.analyzers.check_files()?;
        let key = (meta.uuid.clone(), number);
        if let Some(shard) = self.read_shards().get(&key) {
            shard.use_mappings(&meta.mappings);
            shard.use_slow_log(meta);
            return Ok(Arc::clone(shard));
        }
        let _gate = self.gates.of(&meta.uuid);
        if let Some(shard) = self.read_shards().get(&key) {
            shard.use_mappings(&meta.mappings);
            shard.use_slow_log(meta);
            return Ok(Arc::clone(shard));
        }
        if !held(self) {
            return Err(IndexError::shard_unavailable(&meta.name, number));
        }
        if self.is_deleted(meta) {
            return Err(IndexError::not_found(&meta.name).for_documents());
        }
        let replication = self.read_replicator().clone().map(|to| Replication {
            uuid: meta.uuid.clone(),
            to,
            segments: meta.settings.segment_replication,
        });
        let backup = self.backup(meta, number)?;
        if let Some(backup) = &backup {
            self.bring_back(backup, meta, number)?;
        }
        let dir = self.shard_dir(meta, number);
        let opened = match &meta.settings.searchable {
            Some(of) => self.open_searchable(of, number, &dir, &meta.mappings)?,
            None => Shard::open(&dir, self.writer_memory, &meta.mappings)?,
        };
        let shard = Arc::new(
            opened
                .with_number(number)
                .with_replication(replication)
                .with_watch(Watch::new(&meta.name, self.watchers.clone()))
                .with_term(&meta.uuid, self.terms.clone())
                .with_backup(backup),
        );
        if meta.settings.segment_replication && !self.is_local(&meta.uuid, number) {
            shard.follow(true)?;
        }
        shard.use_slow_log(meta);
        self.write_shards().insert(key, Arc::clone(&shard));
        Ok(shard)
    }

    /// Makes `watcher` see the writes of every primary of this node, opened already or not (ADR 0076).
    pub fn set_watcher(&self, watcher: Arc<dyn Watcher>) {
        self.watchers.set(watcher);
    }

    /// Makes `terms` tell the primary term of every shard, opened already or not (ADR 0105).
    pub fn set_primary_terms(&self, terms: Arc<dyn PrimaryTerms>) {
        self.terms.set(terms);
    }

    /// Makes `replicator` receive the writes of every shard opened from now on.
    pub fn set_replicator(&self, replicator: Arc<dyn Replicator>) {
        *self
            .replicator
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(replicator);
    }

    /// Makes `shards` (index uuid and shard number) the replicas this node holds.
    pub fn set_replica_shards(&self, shards: HashSet<(String, u32)>) {
        *self
            .replicas
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = shards;
    }

    /// Whether this node holds a replica of shard `number` of index `uuid`.
    #[must_use]
    pub fn is_replica(&self, uuid: &str, number: u32) -> bool {
        self.replicas
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(&(uuid.to_owned(), number))
    }

    /// The index with `uuid`.
    pub(super) fn index_of(&self, uuid: &str) -> Result<IndexMeta, IndexError> {
        let mut indices = self.catalog.list().into_iter();
        indices
            .find(|meta| meta.uuid == uuid)
            .ok_or_else(|| IndexError::not_found(uuid))
    }

    /// Shard `number` of the index with `uuid`, when this node holds a copy of it, primary or replica.
    pub(super) fn copy_of(
        &self,
        uuid: &str,
        number: u32,
    ) -> Result<(IndexMeta, Arc<Shard>), IndexError> {
        let meta = self.index_of(uuid)?;
        let shard = self.open_held(&meta, number, |engine| {
            engine.is_replica(uuid, number) || engine.is_local(uuid, number)
        })?;
        Ok((meta, shard))
    }

    /// The targets of a search on `expr` among the shards `wanted` names (index uuid and number), each read from this
    /// node's copy, primary or replica, and the alias filters, as [`Engine::search_targets`] gives them.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::targets`], and `unavailable_shards_exception` for a wanted shard without a copy here.
    pub fn copy_targets(
        &self,
        expr: &str,
        wanted: &HashSet<(String, u32)>,
    ) -> Result<(Vec<crate::search::Target>, crate::search::Filters), IndexError> {
        let held =
            |uuid: &str, number: u32| self.is_local(uuid, number) || self.is_replica(uuid, number);
        if let Some((uuid, number)) = wanted.iter().find(|(uuid, number)| !held(uuid, *number)) {
            let name = self
                .catalog
                .list()
                .into_iter()
                .find(|meta| meta.uuid == *uuid)
                .map_or_else(|| uuid.clone(), |meta| meta.name);
            return Err(IndexError::shard_unavailable(&name, *number));
        }
        let targets = self.targets_where(expr, |uuid, number| {
            wanted.contains(&(uuid.to_owned(), number))
        })?;
        let (_, filters) = self.catalog.resolve_filtered(expr)?;
        Ok((targets, filters))
    }

    /// Refreshes this node's copy of shard `number` of index `uuid`, primary or replica.
    ///
    /// # Errors
    ///
    /// No such copy here, or tantivy fails.
    pub fn refresh_copy(&self, uuid: &str, number: u32) -> Result<(), IndexError> {
        let (_, shard) = self.copy_of(uuid, number)?;
        Ok(shard.refresh()?)
    }

    /// Applies records a primary sent to this node's copy of shard `number` of index `uuid`. Returns the copy's next
    /// `_seq_no`.
    ///
    /// # Errors
    ///
    /// No such copy here, or the WAL or tantivy fails.
    pub fn apply_replicated(
        &self,
        uuid: &str,
        number: u32,
        records: &[Record],
        term: u64,
    ) -> Result<u64, IndexError> {
        let (_, shard) = self.copy_of(uuid, number)?;
        Ok(shard.apply_replicated(records, term)?)
    }

    /// What this node's copy of shard `number` of index `uuid` holds (ADR 0052).
    ///
    /// # Errors
    ///
    /// No such copy here.
    pub fn checkpoint(&self, uuid: &str, number: u32) -> Result<Checkpoint, IndexError> {
        let (_, shard) = self.copy_of(uuid, number)?;
        Ok(shard.checkpoint())
    }

    /// The documents this node's copy of shard `number` of index `uuid` wrote or deleted from `seq_no` on, or `None`
    /// when it does not know them all or they are too many (ADR 0128).
    ///
    /// # Errors
    ///
    /// No such copy here, or reading it fails.
    pub fn written_since(
        &self,
        uuid: &str,
        number: u32,
        seq_no: u64,
    ) -> Result<Option<Vec<String>>, IndexError> {
        let (_, shard) = self.copy_of(uuid, number)?;
        Ok(shard.written_since(seq_no)?)
    }

    /// Gives `send` the operations a copy that holds `held` lacks of this node's primary of shard `number` of index
    /// `uuid`, or `None` when that is not certain. `written` asks that copy which documents it wrote from a `_seq_no`
    /// on ([`Engine::written_since`]). No write reaches the shard until `send` ends, so it can bring a replica up to
    /// date (ADR 0052).
    ///
    /// # Errors
    ///
    /// No such primary here, reading the shard fails, or `send` fails.
    pub fn with_changes<T>(
        &self,
        uuid: &str,
        number: u32,
        held: &Checkpoint,
        written: impl FnOnce(u64) -> Option<Vec<String>>,
        send: impl FnOnce(Option<Source>) -> Result<T, IndexError>,
    ) -> Result<T, IndexError> {
        let (meta, shard) = self.copy_of(uuid, number)?;
        self.check_local(&meta, number)?;
        shard.exclusive(|| send(shard.lacks(held, written)?))
    }

    /// Applies part of a primary's changes to this node's copy of shard `number` of index `uuid`; `next_seq_no` comes
    /// with the last part.
    ///
    /// # Errors
    ///
    /// No such copy here, the part is not of the repair under way, or the WAL or tantivy fails.
    pub fn catch_up_replica(
        &self,
        uuid: &str,
        number: u32,
        records: &[Record],
        next_seq_no: Option<u64>,
        (term, repair): (u64, Option<Repair>),
    ) -> Result<(), IndexError> {
        let (_, shard) = self.copy_of(uuid, number)?;
        Ok(shard.catch_up(records, next_seq_no, term, repair)?)
    }

    /// The bytes on disk of this node's copy of shard `number` of index `uuid`, 0 without one.
    #[must_use]
    pub fn size_of(&self, uuid: &str, number: u32) -> u64 {
        self.copy_of(uuid, number)
            .map_or(0, |(_, shard)| shard.size_on_disk())
    }

    /// Gives `send` every document of this node's primary of shard `number` of index `uuid`. No write reaches the shard
    /// until `send` ends, so it can bring a replica up to date.
    ///
    /// # Errors
    ///
    /// No such primary here, the snapshot fails, or `send` fails.
    pub fn with_snapshot<T>(
        &self,
        uuid: &str,
        number: u32,
        send: impl FnOnce(Source) -> Result<T, IndexError>,
    ) -> Result<T, IndexError> {
        let (meta, shard) = self.copy_of(uuid, number)?;
        self.check_local(&meta, number)?;
        shard.exclusive(|| send(shard.whole()?))
    }

    /// Gives `compare` the next `_seq_no` of this node's primary of shard `number` of index `uuid`, while no write reaches
    /// the shard.
    ///
    /// # Errors
    ///
    /// No such primary here, or `compare` fails.
    pub fn with_end<T>(
        &self,
        uuid: &str,
        number: u32,
        compare: impl FnOnce(u64) -> Result<T, IndexError>,
    ) -> Result<T, IndexError> {
        let (meta, shard) = self.copy_of(uuid, number)?;
        self.check_local(&meta, number)?;
        shard.exclusive(|| compare(shard.checkpoint().next_seq_no))
    }

    /// Replaces this node's copy of shard `number` of index `uuid` with a primary's snapshot.
    ///
    /// # Errors
    ///
    /// No such copy here, or the files cannot be removed or written.
    pub fn restore_replica(
        &self,
        uuid: &str,
        number: u32,
        records: &[Record],
        next_seq_no: u64,
        (term, repair): (u64, Option<Repair>),
    ) -> Result<(), IndexError> {
        let (meta, _) = self.copy_of(uuid, number)?;
        {
            // Behind the gate every open takes, so no request opens the copy while its files go.
            let _gate = self.gates.of(uuid);
            self.close_copy(uuid, number);
            self.remove_files(&meta, number)?;
        }
        let shard = self.open_copy(&meta, number)?;
        if let Some(repair) = &repair {
            shard.start_over(repair);
        }
        shard.restore(records, next_seq_no, term, repair)?;
        Ok(())
    }

    /// Adds a later part of a primary's snapshot to this node's copy of shard `number` of index `uuid`, which
    /// [`Engine::restore_replica`] started with the first part.
    ///
    /// # Errors
    ///
    /// No such copy here, or the files cannot be written.
    pub fn extend_replica(
        &self,
        uuid: &str,
        number: u32,
        records: &[Record],
        next_seq_no: u64,
        (term, repair): (u64, Option<Repair>),
    ) -> Result<(), IndexError> {
        let (_, shard) = self.copy_of(uuid, number)?;
        shard.restore(records, next_seq_no, term, repair)?;
        Ok(())
    }

    /// Removes this node's files of shard `number` of `meta`, which the cluster gave to other nodes: closes the copy and
    /// deletes its tantivy index and WAL. Does nothing when there are none. The caller has already stopped holding the
    /// copy ([`Engine::set_local_shards`] and [`Engine::set_replica_shards`]); a request that checked before that
    /// cannot open the copy again while its files go: it gets `unavailable_shards_exception`.
    pub fn drop_copy(&self, meta: &IndexMeta, number: u32) {
        let _gate = self.gates.of(&meta.uuid);
        self.close_copy(&meta.uuid, number);
        if let Err(err) = self.remove_files(meta, number) {
            tracing::warn!(
                "cannot remove the files of [{}][{number}]: {err}",
                meta.name
            );
        }
    }

    pub(super) fn close_copy(&self, uuid: &str, number: u32) {
        let old = self.write_shards().remove(&(uuid.to_owned(), number));
        if let Some(old) = old {
            old.discard();
        }
    }

    /// Deletes the files of shard `number` of `meta`; the caller holds the index's gate. The history goes first: what a
    /// crash leaves of the others is then of no known term.
    fn remove_files(&self, meta: &IndexMeta, number: u32) -> io::Result<()> {
        let dir = self.shard_dir(meta, number);
        for file in [crate::shard::HISTORY_FILE, super::remote::back::RESTORED] {
            match fs::remove_file(dir.join(file)) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
        }
        for part in ["tantivy", "partial", crate::shard::WAL_DIR] {
            match fs::remove_dir_all(dir.join(part)) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
        }
        Ok(())
    }

    /// How many shards are open.
    #[cfg(test)]
    pub(super) fn open_shards(&self) -> usize {
        self.read_shards().len()
    }

    pub(super) fn read_shards(
        &self,
    ) -> std::sync::RwLockReadGuard<'_, HashMap<(String, u32), Arc<Shard>>> {
        self.shards
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn write_shards(
        &self,
    ) -> std::sync::RwLockWriteGuard<'_, HashMap<(String, u32), Arc<Shard>>> {
        self.shards
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn read_replicator(&self) -> std::sync::RwLockReadGuard<'_, Option<Arc<dyn Replicator>>> {
        self.replicator
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}
