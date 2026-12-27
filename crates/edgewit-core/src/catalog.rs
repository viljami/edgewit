//! Durable index metadata: one `catalog.json` in `data_dir`, replaced atomically on every change (ADR 0005).

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, OnceLock},
};

use serde::{Deserialize, Serialize};

use crate::{
    alias::{
        self,
        actions::{self, Action},
        routing::Routes,
    },
    atomic_file, data_stream,
    error::IndexError,
    search::query::Query,
    settings::Level,
    settings::remote_store::RemoteStore,
};

const CATALOG_FILE: &str = "catalog.json";

/// The on-disk format. Internal: it may change until the catalog is released.
#[derive(Default, Serialize, Deserialize)]
struct CatalogFile {
    indices: Vec<IndexMeta>,
}

pub type Indices = BTreeMap<String, IndexMeta>;

#[derive(Debug)]
pub struct Catalog {
    dir: PathBuf,
    /// Held through the fsync of a change, so changes are serialized and memory never runs ahead of disk.
    indices: Mutex<Indices>,
    /// Indices defined by files in `index_definitions_dir`: the API cannot delete them (spec §6, Q9).
    protected: Mutex<BTreeSet<String>>,
    limit: Limit,
    /// Where new indices keep their segments and write-ahead log (ADR 0142).
    remote: OnceLock<RemoteStore>,
    synonyms: Synonyms,
}

impl Catalog {
    /// Creates `data_dir` if missing, loads `catalog.json` if present and writes it back, which proves
    /// `data_dir` is a writable directory. A `catalog.json.tmp` left by a crash is never read.
    ///
    /// # Errors
    ///
    /// Any I/O or parse failure, with a message naming the path.
    pub fn open(data_dir: &Path) -> io::Result<Self> {
        let context =
            |err: io::Error| io::Error::new(err.kind(), format!("{}: {err}", data_dir.display()));
        fs::create_dir_all(data_dir).map_err(context)?;
        let mut indices = load(&data_dir.join(CATALOG_FILE)).map_err(context)?;
        let synonyms = Synonyms::default();
        synonyms.reload(data_dir, &mut indices).map_err(context)?;
        commit(data_dir, &indices).map_err(context)?;
        Ok(Self {
            dir: data_dir.to_owned(),
            indices: Mutex::new(indices),
            protected: Mutex::default(),
            limit: Limit::default(),
            remote: OnceLock::new(),
            synonyms,
        })
    }

    /// Reads `catalog.json` and the synonyms sets again, after another node's cluster manager replaced them (ADR 0022).
    ///
    /// # Errors
    ///
    /// A file cannot be read or parsed; what is in memory stays.
    pub fn reload(&self) -> io::Result<()> {
        let mut next = load(&self.dir.join(CATALOG_FILE))?;
        let mut indices = self.lock();
        self.synonyms.reload(&self.dir, &mut next)?;
        *indices = next;
        Ok(())
    }

    /// Keeps every index created from now on in the repositories `remote`. The first call counts.
    pub fn keep_in(&self, remote: RemoteStore) {
        let _ = self.remote.set(remote);
    }

    /// Where new indices keep their segments and write-ahead log, when in repositories.
    #[must_use]
    pub fn remote(&self) -> Option<&RemoteStore> {
        self.remote.get()
    }

    /// # Errors
    ///
    /// `resource_already_exists_exception` when the name exists (nothing is written), those of a new data stream when
    /// `meta` starts one, or `i_o_exception`.
    pub fn create(&self, mut meta: IndexMeta) -> Result<(), IndexError> {
        if let Some(remote) = self.remote().filter(|_| meta.settings.searchable.is_none()) {
            meta.settings.keep_in(remote.clone());
        }
        meta.settings.check_search_replicas()?;
        meta.settings.check_active_copies()?;
        let mut indices = self.lock();
        data_stream::check_new(&indices, &meta)?;
        check_free(&indices, &meta.name)?;
        let mut next = indices.clone();
        next.insert(meta.name.clone(), meta);
        alias::check(&next)?;
        self.replace(&mut indices, next)
    }

    /// Checks that a new index can have the name `name`.
    ///
    /// # Errors
    ///
    /// `invalid_index_name_exception` for a bad name or an alias's, `resource_already_exists_exception` for an index's.
    pub fn check_new(&self, name: &str) -> Result<(), IndexError> {
        crate::name::validate(name)?;
        check_free(&self.lock(), name)
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<IndexMeta> {
        self.lock().get(name).cloned()
    }

    /// Whether the index `name` exists; an alias is not an index.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.lock().contains_key(name)
    }

    /// Whether `name` is an alias.
    #[must_use]
    pub fn is_alias(&self, name: &str) -> bool {
        self.lock()
            .values()
            .any(|index| index.aliases.contains_key(name))
    }

    /// How many indices exist.
    #[must_use]
    pub fn count(&self) -> usize {
        self.lock().len()
    }

    /// All indices, sorted by name.
    #[must_use]
    pub fn list(&self) -> Vec<IndexMeta> {
        self.lock().values().cloned().collect()
    }

    /// Resolves a multi-target `{index}` expression to existing names, sorted and without duplicates (ADR 0005); an
    /// alias or a data stream stands for its indices. Parts split on `,`; `*` matches every index and `_all` does too, but only as the whole expression (T-98); a part
    /// with `*` is a glob that may match nothing.
    ///
    /// # Errors
    ///
    /// In a comma list, `invalid_index_name_exception` for a part starting with `_` (`a,_all` included), as OpenSearch
    /// reads it as a concrete name; otherwise `index_not_found_exception` for the first part that is neither a glob nor
    /// an existing name.
    pub fn resolve(&self, expr: &str) -> Result<Vec<String>, IndexError> {
        resolve_in(&self.lock(), expr, Reach::Streams)
    }

    /// Resolves `expr` like [`Catalog::resolve`] and returns, for each index that is reached only through aliases
    /// with filters, the query those filters make ([`alias::filters`]).
    ///
    /// # Errors
    ///
    /// Those of [`Catalog::resolve`].
    pub fn resolve_filtered(
        &self,
        expr: &str,
    ) -> Result<(Vec<String>, BTreeMap<String, Query>), IndexError> {
        let indices = self.lock();
        let names = resolve_in(&indices, expr, Reach::Streams)?;
        Ok((names, alias::filters(&indices, expr)))
    }

    /// The filters of [`Catalog::resolve_filtered`] as their aliases have them.
    #[must_use]
    pub fn filter_bodies(&self, expr: &str) -> BTreeMap<String, Vec<serde_json::Value>> {
        alias::given_filters(&self.lock(), expr, |alias| alias.filter.clone())
    }

    /// The shards that a search of `expr` with the `routing` parameter `given` reads ([`Routes::new`]).
    #[must_use]
    pub fn routes(&self, expr: &str, given: Option<&str>) -> Routes {
        Routes::new(&self.lock(), expr, given)
    }

    /// How `expr` reaches each index ([`alias::named::named`]).
    #[must_use]
    pub fn named(&self, expr: &str) -> BTreeMap<String, alias::named::Named> {
        alias::named::named(&self.lock(), expr)
    }

    /// The index a write to `name` (an index or an alias) goes to ([`alias::write_index`]).
    ///
    /// # Errors
    ///
    /// Those of [`alias::write_index`].
    pub fn write_index(&self, name: &str) -> Result<String, IndexError> {
        alias::write_index(&self.lock(), name)
    }

    /// The index a single-document read of `name` (an index or an alias) goes to ([`alias::single_index`]).
    ///
    /// # Errors
    ///
    /// Those of [`alias::single_index`].
    pub fn single_index(&self, name: &str) -> Result<String, IndexError> {
        alias::single_index(&self.lock(), name)
    }

    /// Applies the actions of `POST /_aliases` in one commit, or none of them ([`actions::apply`]). Returns the
    /// indices `remove_index` deleted, so their documents can go too.
    ///
    /// # Errors
    ///
    /// Those of [`actions::apply`], or `i_o_exception`.
    pub fn update_aliases(&self, list: &[Action]) -> Result<Vec<IndexMeta>, IndexError> {
        let mut indices = self.lock();
        let mut next = indices.clone();
        let deleted = actions::apply(&mut next, list, |names| {
            self.check_deletable(names)?;
            data_stream::check_deletable(&indices, names)
        })?;
        self.replace(&mut indices, next)?;
        Ok(deleted)
    }

    /// Removes the aliases matching any of `patterns` (names, `*` globs, `_all`) from the indices `expr` resolves
    /// to, in one commit.
    ///
    /// # Errors
    ///
    /// Those of [`Catalog::resolve`], `aliases_not_found_exception` when nothing matched, or `i_o_exception`.
    pub fn remove_aliases(&self, expr: &str, patterns: &str) -> Result<(), IndexError> {
        let mut indices = self.lock();
        let targets = data_stream::aliases::of_action(&indices, expr)?;
        actions::check_targets(&indices, &targets)?;
        let mut next = indices.clone();
        let patterns: Vec<String> = patterns.split(',').map(str::to_owned).collect();
        if !actions::remove(&mut next, &targets, &patterns) {
            return Err(IndexError::aliases_not_found(&patterns.join(",")));
        }
        self.replace(&mut indices, next)
    }

    /// Resolves `expr` like [`Catalog::resolve`] and deletes the result in one commit, under one lock, so a
    /// concurrent change cannot slip in between. Returns the deleted indices, so their documents can go too.
    ///
    /// # Errors
    ///
    /// Those of [`Catalog::resolve`], `illegal_argument_exception` when a resolved index is protected or takes a
    /// data stream's writes (nothing is deleted), or `i_o_exception`.
    pub fn delete_resolved(&self, expr: &str) -> Result<Vec<IndexMeta>, IndexError> {
        let mut indices = self.lock();
        for Part { text: part, .. } in parts(expr) {
            if !indices.contains_key(part) && alias::exists(&indices, part) {
                return Err(IndexError::illegal_argument(format!(
                    "The provided expression [{part}] matches an alias, specify the corresponding concrete indices \
                     instead."
                )));
            }
        }
        let names = resolve_in(&indices, expr, Reach::Indices)?;
        check_blocks(&indices, &names, Level::Placement)?;
        self.check_deletable(&names)?;
        data_stream::check_deletable(&indices, &names)?;
        let mut next = indices.clone();
        let deleted = names.iter().filter_map(|name| next.remove(name)).collect();
        self.replace(&mut indices, next)?;
        Ok(deleted)
    }

    /// Deletes all `names` in one commit, or none of them.
    ///
    /// # Errors
    ///
    /// `index_not_found_exception` for the first missing name, `illegal_argument_exception` for a protected one or one
    /// that takes a data stream's writes, or
    /// `i_o_exception`.
    pub fn delete(&self, names: &[String]) -> Result<(), IndexError> {
        let mut indices = self.lock();
        self.check_deletable(names)?;
        data_stream::check_deletable(&indices, names)?;
        let mut next = indices.clone();
        for name in names {
            next.remove(name)
                .ok_or_else(|| IndexError::not_found(name))?;
        }
        self.replace(&mut indices, next)
    }

    /// Resolves `expr` like [`Catalog::resolve`] and applies `change` to every result in one commit, or to none of
    /// them, under one lock, unless a block of one refuses `level`. Returns the changed names.
    ///
    /// # Errors
    ///
    /// Those of [`Catalog::resolve_for`], the first error `change` returns, or `i_o_exception`; nothing is changed.
    pub fn update_resolved(
        &self,
        expr: &str,
        level: Option<Level>,
        change: impl Fn(&mut IndexMeta) -> Result<(), IndexError>,
    ) -> Result<Vec<String>, IndexError> {
        let mut indices = self.lock();
        let names = resolve_in(&indices, expr, Reach::Streams)?;
        if let Some(level) = level {
            check_blocks(&indices, &names, level)?;
        }
        let mut next = indices.clone();
        for name in &names {
            if let Some(meta) = next.get_mut(name) {
                change(meta)?;
            }
        }
        self.replace(&mut indices, next)?;
        Ok(names)
    }

    /// Applies `change` to every named index in one commit, or to none of them.
    ///
    /// # Errors
    ///
    /// `index_not_found_exception` for the first missing name, the first error `change` returns, or `i_o_exception`.
    pub fn update(
        &self,
        names: &[String],
        change: impl Fn(&mut IndexMeta) -> Result<(), IndexError>,
    ) -> Result<(), IndexError> {
        let mut indices = self.lock();
        let mut next = indices.clone();
        for name in names {
            change(
                next.get_mut(name)
                    .ok_or_else(|| IndexError::not_found(name))?,
            )?;
        }
        self.replace(&mut indices, next)
    }

    /// Applies `change` to the indices in one commit, or not at all when it fails; afterwards the alias rules
    /// ([`alias::check`]) must still hold. For changes that touch several indices at once, such as a rollover.
    ///
    /// # Errors
    ///
    /// The error `change` returns, those of [`alias::check`], or `i_o_exception`.
    pub fn transact<T>(
        &self,
        change: impl FnOnce(&mut Indices) -> Result<T, IndexError>,
    ) -> Result<T, IndexError> {
        let mut indices = self.lock();
        let mut next = indices.clone();
        let result = change(&mut next)?;
        alias::check(&next)?;
        self.replace(&mut indices, next)?;
        Ok(result)
    }

    /// Refuses from now on a change after which the open indices have more shard copies than `most` answers then
    /// (ADR 0133), unless it adds none.
    pub fn limit_shards(&self, most: impl Fn() -> u64 + Send + Sync + 'static) {
        self.limit.set(Box::new(most));
    }

    /// Marks `names` as defined by files: [`Catalog::delete`] and [`Catalog::delete_resolved`] refuse them from now on.
    pub fn protect(&self, names: impl IntoIterator<Item = String>) {
        lock(&self.protected).extend(names);
    }

    /// `illegal_argument_exception` for the first protected name in `names`.
    pub(crate) fn check_deletable(&self, names: &[String]) -> Result<(), IndexError> {
        let protected = lock(&self.protected);
        match names.iter().find(|name| protected.contains(*name)) {
            Some(name) => Err(IndexError::illegal_argument(format!(
                "index [{name}] is defined by a file in index_definitions_dir and cannot be deleted"
            ))),
            None => Ok(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Indices> {
        // A panic while holding the lock cannot leave memory ahead of disk: `replace` swaps only after the commit.
        lock(&self.indices)
    }

    fn replace(&self, indices: &mut Indices, mut next: Indices) -> Result<(), IndexError> {
        self.limit.check(indices, &next)?;
        synonyms::bind(indices, &mut next, &self.synonyms())?;
        commit(&self.dir, &next)?;
        *indices = next;
        Ok(())
    }
}

/// Locks `mutex`, also after a panic while it was held.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether `name` matches `pattern`, where each `*` matches any run of characters. `_all` matches everything.
#[must_use]
pub fn glob_matches(pattern: &str, name: &str) -> bool {
    if pattern == "_all" {
        return true;
    }
    let mut segments = pattern.split('*');
    let first = segments.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let mut segments: Vec<&str> = segments.collect();
    let Some(last) = segments.pop() else {
        return rest.is_empty();
    };
    for segment in segments {
        match rest.find(segment) {
            Some(at) => rest = &rest[at + segment.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

fn load(path: &Path) -> io::Result<Indices> {
    let file: CatalogFile = match atomic_file::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => CatalogFile::default(),
        Err(err) => return Err(err),
    };
    Ok(file
        .indices
        .into_iter()
        .map(|meta| (meta.name.clone(), meta))
        .collect())
}

/// Replaces `catalog.json` atomically and durably ([`atomic_file::write`]).
fn commit(dir: &Path, indices: &Indices) -> io::Result<()> {
    let file = CatalogFile {
        indices: indices.values().cloned().collect(),
    };
    atomic_file::write(dir, CATALOG_FILE, &serde_json::to_vec(&file)?)
}

/// Refuses `name` when an index or an alias has it.
fn check_free(indices: &Indices, name: &str) -> Result<(), IndexError> {
    if let Some(existing) = indices.get(name) {
        return Err(IndexError::already_exists_with_uuid(
            &existing.name,
            &existing.uuid,
        ));
    }
    if alias::exists(indices, name) {
        return Err(IndexError {
            index_uuid: Some("_na_".to_owned()),
            ..IndexError::invalid_new_name(name, "already exists as alias")
        });
    }
    Ok(())
}

mod blocks;
mod expression;
mod limit;
mod meta;
mod resolve;
mod search_pipeline;
mod states;
mod streams;
mod synonyms;

pub(crate) use blocks::check_blocks;
use limit::Limit;
pub use synonyms::Changed;
use synonyms::Synonyms;

pub(crate) use expression::{Added, added};
pub use expression::{Part, parts};
pub use meta::IndexMeta;
pub use resolve::refuse_stateless;
pub(crate) use resolve::{Reach, resolve_in, shows_hidden};
pub use states::{States, as_sent, with_hidden};

#[cfg(test)]
mod tests;
