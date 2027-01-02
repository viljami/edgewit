//! Snapshot repositories of type `fs` (ADR 0025): a directory under one of `path.repo`'s, shared by every node of a
//! cluster. The registry is `repositories.json` in the data directory, read on every call, so a cluster node sees
//! what the manager published without a reload.
//! <https://docs.opensearch.org/3.10/api-reference/snapshots/create-repository/>

use std::{
    collections::BTreeMap,
    io,
    path::{Component, Path, PathBuf},
    sync::{Arc, OnceLock, RwLock},
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    catalog::IndexMeta,
    engine::{Engine, remote::deleted::Deleted},
    error::{ErrorKind, IndexError},
    searchable::place::Place,
    settings::blocks,
    vault::Vault,
};

pub mod blobs;
pub mod layout;
mod limits;
pub mod store;
pub mod system;
pub mod taker;

use limits::{Limits, Paces};
use store::{FsStore, Store, sealed::SealedStore};

/// The registry's file in the data directory.
pub const FILE: &str = "repositories.json";

/// A registered repository: its `type` and `settings`, as `PUT /_snapshot/{repo}` gave them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Repository {
    #[serde(rename = "type")]
    pub kind: String,
    pub settings: Map<String, Value>,
}

/// Opens the repositories that are not `fs`: object stores (ADR 0069).
pub trait Remote: Send + Sync + std::fmt::Debug {
    /// The store of repository `name`, or `None` when its type is not one this opens.
    ///
    /// # Errors
    ///
    /// The settings do not describe a store, as a `repository_exception`.
    fn open(
        &self,
        name: &str,
        repository: &Repository,
    ) -> Option<Result<Arc<dyn Store>, IndexError>>;
}

/// The repositories of one node, and the directories `path.repo` allows them in.
#[derive(Debug)]
pub struct Repositories {
    dir: PathBuf,
    allowed: RwLock<Vec<PathBuf>>,
    remote: RwLock<Option<Arc<dyn Remote>>>,
    /// What encrypts every repository's files, if anything does (ADR 0167).
    vault: OnceLock<Arc<Vault>>,
    /// Those the node's configuration defines ([`system`]).
    system: OnceLock<BTreeMap<String, Repository>>,
    /// What deleted indices left in them.
    pub(crate) deleted: Deleted,
    /// The parts of snapshots that this node searches (ADR 0143).
    pub cache: Place,
    takers: OnceLock<Arc<dyn taker::Takers>>,
    paces: Paces,
}

impl Repositories {
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.to_owned(),
            allowed: RwLock::new(Vec::new()),
            remote: RwLock::new(None),
            vault: OnceLock::new(),
            system: OnceLock::new(),
            deleted: Deleted::default(),
            cache: Place::new(data_dir),
            takers: OnceLock::new(),
            paces: Paces::default(),
        }
    }

    /// Opens the repository types other than `fs` with `remote`.
    pub fn set_remote(&self, remote: Arc<dyn Remote>) {
        *self
            .remote
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(remote);
    }

    /// Encrypts what is written into the repositories from now on with `vault`. Only the first call counts.
    pub fn encrypt(&self, vault: Arc<Vault>) {
        let _ = self.vault.set(vault);
    }

    /// Sets `path.repo`.
    pub fn allow(&self, paths: Vec<PathBuf>) {
        *self
            .allowed
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = paths;
    }

    /// Every repository, by name.
    ///
    /// # Errors
    ///
    /// The registry cannot be read or parsed.
    pub fn all(&self) -> io::Result<BTreeMap<String, Repository>> {
        let mut all: BTreeMap<_, _> = match crate::atomic_file::read(&self.dir.join(FILE)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
            Err(err) => return Err(err),
        };
        all.extend(self.system().clone());
        Ok(all)
    }

    /// The repository `name` and its store.
    ///
    /// # Errors
    ///
    /// `repository_missing_exception` when there is none.
    pub fn get(&self, name: &str) -> Result<(Repository, Arc<dyn Store>), IndexError> {
        let repository = self.all()?.remove(name).ok_or_else(|| {
            IndexError::of(
                ErrorKind::RepositoryMissingException,
                format!("[{name}] missing"),
            )
        })?;
        let store = self.open(name, &repository)?;
        Ok((repository, store))
    }

    /// Registers `name` from a `PUT /_snapshot/{repo}` body and creates its directory.
    ///
    /// # Errors
    ///
    /// A body that is not an `fs` repository with a `location`, a location outside `path.repo`, or the registry or
    /// the directory cannot be written.
    pub fn put(&self, name: &str, body: &Value) -> Result<(), IndexError> {
        self.register(name, body, true)
    }

    /// [`put`](Self::put), where a read-only repository may have no directory yet unless `verify`.
    ///
    /// # Errors
    ///
    /// Those of [`put`](Self::put).
    pub fn register(&self, name: &str, body: &Value, verify: bool) -> Result<(), IndexError> {
        let kind = body["type"].as_str().unwrap_or_default();
        if kind.is_empty() {
            return Err(IndexError::validation("type is missing"));
        }
        let settings: Map<String, Value> = body["settings"]
            .as_object()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|(key, value)| {
                let text = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned);
                (key, Value::String(text))
            })
            .collect();
        let repository = Repository {
            kind: kind.to_owned(),
            settings,
        };
        if self.is_unchanged(name, &repository)? {
            return Ok(());
        }
        let read_only = Limits::of(name, &repository)?.read_only;
        if kind == "fs" {
            let location = self.location(name, &repository)?;
            if !read_only {
                std::fs::create_dir_all(location)?;
            } else if verify && !location.is_dir() {
                return Err(unverified(name, &location));
            }
        } else {
            self.open(name, &repository)?;
        }
        let mut all = self.all()?;
        all.insert(name.to_owned(), repository);
        self.save(&all)
    }

    /// Unregisters the repositories `names` (comma-separated, `*` wildcards); their files stay.
    ///
    /// # Errors
    ///
    /// `repository_missing_exception` when a name matches none.
    pub fn delete(&self, names: &str) -> Result<(), IndexError> {
        let mut all = self.all()?;
        for pattern in names.split(',') {
            let matching: Vec<String> = all
                .keys()
                .filter(|name| crate::catalog::glob_matches(pattern, name))
                .cloned()
                .collect();
            if matching.is_empty() {
                return Err(IndexError::of(
                    ErrorKind::RepositoryMissingException,
                    format!("[{pattern}] missing"),
                ));
            }
            for name in matching {
                self.may_delete(&name)?;
                all.remove(&name);
            }
        }
        self.save(&all)
    }

    /// The store of `repository`: its directory for `fs`, else what [`Remote`] opens.
    fn open(&self, name: &str, repository: &Repository) -> Result<Arc<dyn Store>, IndexError> {
        let store = self.open_plain(name, repository)?;
        Ok(Arc::new(SealedStore::new(store, self.vault.get().cloned())))
    }

    /// The store of `repository` as its files are.
    fn open_plain(
        &self,
        name: &str,
        repository: &Repository,
    ) -> Result<Arc<dyn Store>, IndexError> {
        if repository.kind == "fs" {
            let location = self.location(name, repository)?;
            return Ok(Arc::new(FsStore::new(&location)));
        }
        let remote = self
            .remote
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        remote
            .and_then(|remote| remote.open(name, repository))
            .unwrap_or_else(|| {
                Err(repository_error(
                    name,
                    &format!("repository type [{}] does not exist", repository.kind),
                ))
            })
    }

    fn save(&self, all: &BTreeMap<String, Repository>) -> Result<(), IndexError> {
        let own: BTreeMap<_, _> = all
            .iter()
            .filter(|(name, _)| !self.system().contains_key(*name))
            .collect();
        let bytes = serde_json::to_vec_pretty(&own).map_err(io::Error::other)?;
        crate::atomic_file::write(&self.dir, FILE, &bytes)?;
        Ok(())
    }

    /// The directory of `repository`: its `location`, relative to the first `path.repo` when not absolute, which
    /// must lie inside one of `path.repo`'s.
    fn location(&self, name: &str, repository: &Repository) -> Result<PathBuf, IndexError> {
        let location = repository
            .settings
            .get("location")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if location.is_empty() {
            return Err(repository_error(name, "missing location"));
        }
        let allowed = self
            .allowed
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let Some(first) = allowed.first() else {
            return Err(repository_error(
                name,
                &format!(
                    "location [{location}] doesn't match any of the locations specified by path.repo because this \
                     setting is empty"
                ),
            ));
        };
        let path = normalize(&first.join(location));
        // Symbolic links are followed on both sides, so a link inside `path.repo` cannot lead out of it.
        let resolved = resolve(&path);
        if allowed
            .iter()
            .any(|root| resolved.starts_with(resolve(&normalize(root))))
        {
            Ok(path)
        } else {
            Err(repository_error(
                name,
                &format!(
                    "location [{location}] doesn't match any of the locations specified by path.repo"
                ),
            ))
        }
    }
}

/// The body that creates an index like `meta`: its `GET /{index}` rendering without the settings OpenSearch sets
/// itself (`uuid`, `creation_date`, `provided_name`, `version`, `replication`, `remote_store`, `searchable_snapshot`, `store`)
/// and those of its tier: the new index starts on the hot nodes.
#[must_use]
pub fn create_body(meta: &IndexMeta) -> Value {
    let mut body = crate::render::index(meta);
    if let Some(settings) = body["settings"]["index"].as_object_mut() {
        for private in [
            "uuid",
            "creation_date",
            "provided_name",
            "version",
            "replication",
            "remote_store",
            "searchable_snapshot",
            "store",
            "tiering",
            "warm",
            "composite_store",
        ] {
            settings.remove(private);
        }
        if let Some(blocks) = settings.get_mut("blocks").and_then(Value::as_object_mut) {
            blocks.remove(blocks::SEARCH_ONLY);
        }
    }
    body
}

/// Writes every shard of `indices` whose primary is on this node into `snapshot` at `location`, each as it is at one
/// moment; writes wait only until its documents are listed, not until they are read and written. Returns how many shards it wrote.
///
/// # Errors
///
/// A shard cannot be read or written.
pub fn write_primaries(
    engine: &Engine,
    location: &dyn Store,
    snapshot: &str,
    indices: &[IndexMeta],
) -> Result<u64, IndexError> {
    let mut written = 0;
    for meta in indices {
        for number in
            (0..meta.settings.number_of_shards).filter(|n| engine.is_local(&meta.uuid, *n))
        {
            let source = engine.with_snapshot(&meta.uuid, number, Ok)?;
            layout::write_shard(
                location,
                snapshot,
                &meta.name,
                number,
                source.records.iter(),
            )?;
            written += 1;
        }
    }
    Ok(written)
}

/// The refusal of a read-only repository `name` whose directory is not there.
fn unverified(name: &str, location: &Path) -> IndexError {
    IndexError::of(
        ErrorKind::RepositoryVerificationException,
        format!("[{name}] path  is not accessible on cluster-manager node"),
    )
    .with_caused_by(IndexError::of(
        ErrorKind::NoSuchFileException,
        location.display().to_string(),
    ))
}

/// `repository_exception` for `name`.
#[must_use]
pub fn repository_error(name: &str, why: &str) -> IndexError {
    IndexError::of(ErrorKind::RepositoryException, format!("[{name}] {why}"))
}

/// `path` without `.` and `..`, so a location cannot climb out of `path.repo`.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// `path` with every symbolic link in its existing part followed: its longest existing ancestor canonicalized, and
/// the rest, which does not exist yet, appended as it is.
fn resolve(path: &Path) -> PathBuf {
    let mut existing = path;
    let mut rest = Vec::new();
    loop {
        if let Ok(real) = std::fs::canonicalize(existing) {
            return rest.iter().rev().fold(real, |path, part| path.join(part));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                existing = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

#[cfg(test)]
mod tests;
