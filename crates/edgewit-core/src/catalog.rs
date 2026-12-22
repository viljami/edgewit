//! Durable index metadata: one `catalog.json` in `data_dir`, replaced atomically on every change (ADR 0005).

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};

use crate::{
    alias::{
        self, Alias,
        actions::{self, Action},
    },
    atomic_file,
    error::IndexError,
    mapping::Mappings,
    search::query::Query,
    settings::IndexSettings,
};

const CATALOG_FILE: &str = "catalog.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexMeta {
    pub name: String,
    pub uuid: String,
    /// Epoch milliseconds.
    pub creation_date: u64,
    /// Catalogs written before T-52 have none: they get OpenSearch's defaults, as every index had then.
    #[serde(default)]
    pub settings: IndexSettings,
    /// Catalogs written before T-53 have none: they get the default, `dynamic: strict` without fields.
    #[serde(default)]
    pub mappings: Mappings,
    /// The aliases that point to this index (T-147). Catalogs written before have none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub aliases: BTreeMap<String, Alias>,
    /// Closed with `POST /{index}/_close`: its data stays, but it can be neither read nor written until opened.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
    /// For a search by a user with field-level security: the fields shown ([`crate::restrict`]). Never stored.
    #[serde(skip)]
    pub shown_fields: Option<std::sync::Arc<crate::restrict::FieldRule>>,
    /// For a search by a user with field masking: the fields masked ([`crate::restrict::mask`]). Never stored.
    #[serde(skip)]
    pub masked_fields: Option<crate::restrict::Masked>,
}

impl IndexMeta {
    /// A new index named `name`, created now, with a fresh uuid: 16 random bytes as URL-safe base64 without
    /// padding, like OpenSearch's (ADR 0005).
    ///
    /// # Errors
    ///
    /// When the system has no randomness or its clock is before 1970.
    pub fn new(name: &str) -> io::Result<Self> {
        let mut bytes = [0_u8; 16];
        getrandom::fill(&mut bytes).map_err(io::Error::other)?;
        let creation_date = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_millis();
        Ok(Self {
            name: name.to_owned(),
            uuid: URL_SAFE_NO_PAD.encode(bytes),
            creation_date: u64::try_from(creation_date).map_err(io::Error::other)?,
            settings: IndexSettings::default(),
            mappings: Mappings::default(),
            aliases: BTreeMap::new(),
            closed: false,
            shown_fields: None,
            masked_fields: None,
        })
    }
}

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
        let indices = load(&data_dir.join(CATALOG_FILE)).map_err(context)?;
        commit(data_dir, &indices).map_err(context)?;
        Ok(Self {
            dir: data_dir.to_owned(),
            indices: Mutex::new(indices),
            protected: Mutex::default(),
        })
    }

    /// Reads `catalog.json` again, after another node's cluster manager replaced it (ADR 0022).
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed; the indices in memory stay.
    pub fn reload(&self) -> io::Result<()> {
        let indices = load(&self.dir.join(CATALOG_FILE))?;
        *self.lock() = indices;
        Ok(())
    }

    /// # Errors
    ///
    /// `resource_already_exists_exception` when the name exists (nothing is written), or `i_o_exception`.
    pub fn create(&self, meta: IndexMeta) -> Result<(), IndexError> {
        let mut indices = self.lock();
        if let Some(existing) = indices.get(&meta.name) {
            return Err(IndexError::already_exists_with_uuid(
                &existing.name,
                &existing.uuid,
            ));
        }
        if alias::exists(&indices, &meta.name) {
            return Err(IndexError {
                index_uuid: Some("_na_".to_owned()),
                ..IndexError::invalid_new_name(&meta.name, "already exists as alias")
            });
        }
        let mut next = indices.clone();
        next.insert(meta.name.clone(), meta);
        alias::check(&next)?;
        self.replace(&mut indices, next)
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

    /// Resolves a multi-target `{index}` expression to existing names, sorted and without duplicates (ADR 0005):
    /// parts split on `,`; `*` matches every index and `_all` does too, but only as the whole expression (T-98); a part
    /// with `*` is a glob that may match nothing.
    ///
    /// # Errors
    ///
    /// In a comma list, `invalid_index_name_exception` for a part starting with `_` (`a,_all` included), as OpenSearch
    /// reads it as a concrete name; otherwise `index_not_found_exception` for the first part that is neither a glob nor
    /// an existing name.
    pub fn resolve(&self, expr: &str) -> Result<Vec<String>, IndexError> {
        resolve_in(&self.lock(), expr, true)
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
        let names = resolve_in(&indices, expr, true)?;
        Ok((names, alias::filters(&indices, expr)))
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
        let deleted = actions::apply(&mut next, list, |names| self.check_deletable(names))?;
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
        let names = resolve_in(&indices, expr, true)?;
        let mut next = indices.clone();
        let patterns: Vec<String> = patterns.split(',').map(str::to_owned).collect();
        if !actions::remove(&mut next, &names, &patterns) {
            return Err(IndexError::aliases_not_found(&patterns.join(",")));
        }
        self.replace(&mut indices, next)
    }

    /// Resolves `expr` like [`Catalog::resolve`] and deletes the result in one commit, under one lock, so a
    /// concurrent change cannot slip in between. Returns the deleted indices, so their documents can go too.
    ///
    /// # Errors
    ///
    /// Those of [`Catalog::resolve`], `illegal_argument_exception` when a resolved index is protected (nothing is
    /// deleted), or `i_o_exception`.
    pub fn delete_resolved(&self, expr: &str) -> Result<Vec<IndexMeta>, IndexError> {
        let mut indices = self.lock();
        for part in expr.split(',') {
            if !indices.contains_key(part) && alias::exists(&indices, part) {
                return Err(IndexError::illegal_argument(format!(
                    "The provided expression [{part}] matches an alias, specify the corresponding concrete indices \
                     instead."
                )));
            }
        }
        let names = resolve_in(&indices, expr, false)?;
        self.check_deletable(&names)?;
        let mut next = indices.clone();
        let deleted = names.iter().filter_map(|name| next.remove(name)).collect();
        self.replace(&mut indices, next)?;
        Ok(deleted)
    }

    /// Deletes all `names` in one commit, or none of them.
    ///
    /// # Errors
    ///
    /// `index_not_found_exception` for the first missing name, `illegal_argument_exception` for a protected one, or
    /// `i_o_exception`.
    pub fn delete(&self, names: &[String]) -> Result<(), IndexError> {
        let mut indices = self.lock();
        self.check_deletable(names)?;
        let mut next = indices.clone();
        for name in names {
            next.remove(name)
                .ok_or_else(|| IndexError::not_found(name))?;
        }
        self.replace(&mut indices, next)
    }

    /// Resolves `expr` like [`Catalog::resolve`] and applies `change` to every result in one commit, or to none of
    /// them, under one lock. Returns the changed names.
    ///
    /// # Errors
    ///
    /// Those of [`Catalog::resolve`], the first error `change` returns, or `i_o_exception`; nothing is changed.
    pub fn update_resolved(
        &self,
        expr: &str,
        change: impl Fn(&mut IndexMeta) -> Result<(), IndexError>,
    ) -> Result<Vec<String>, IndexError> {
        let mut indices = self.lock();
        let names = resolve_in(&indices, expr, true)?;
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

    fn replace(&self, indices: &mut Indices, next: Indices) -> Result<(), IndexError> {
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

/// [`Catalog::resolve`] over `indices`, for callers that already hold the lock. With `aliases`, a name or glob also
/// matches aliases, standing for their indices.
pub(crate) fn resolve_in(
    indices: &Indices,
    expr: &str,
    aliases: bool,
) -> Result<Vec<String>, IndexError> {
    let mut names = BTreeSet::new();
    let is_list = expr.contains(',');
    for part in expr.split(',') {
        if is_list && part.starts_with('_') {
            return Err(IndexError::invalid_name(part, "must not start with '_'"));
        }
        if part == "_all" || part.contains('*') {
            names.extend(
                indices
                    .keys()
                    .filter(|name| glob_matches(part, name))
                    .cloned(),
            );
            if aliases && part != "_all" {
                names.extend(
                    indices
                        .values()
                        .filter(|meta| meta.aliases.keys().any(|name| glob_matches(part, name)))
                        .map(|meta| meta.name.clone()),
                );
            }
        } else if indices.contains_key(part) {
            names.insert(part.to_owned());
        } else if aliases && alias::exists(indices, part) {
            names.extend(
                alias::members(indices, part)
                    .into_iter()
                    .map(|meta| meta.name.clone()),
            );
        } else {
            return Err(IndexError::not_found(part));
        }
    }
    Ok(names.into_iter().collect())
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
    let file: CatalogFile = match fs::read(path) {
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

#[cfg(test)]
mod tests;
