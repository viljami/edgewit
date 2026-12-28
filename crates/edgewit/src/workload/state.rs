//! The groups of the cluster, kept in `<data_dir>/workload.json`, which the cluster manager publishes, and what this node
//! counts of them.

use std::{
    collections::{BTreeMap, HashMap},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock, Weak},
};

use edgewit_core::error::IndexError;
use edgewit_workload::{
    DEFAULT_GROUP, group::Group, groups::Groups, permits::Permits, rules::Rules,
};
use serde::{Deserialize, Serialize};

use super::{
    jobs::Jobs,
    pressure::Pressure,
    tally::{Counts, Tally},
};
use crate::cluster::Cluster;

/// The file, below `data_dir`.
pub const FILE: &str = "workload.json";

/// What the file holds.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    #[serde(default)]
    pub groups: Groups,
    #[serde(default)]
    pub rules: Rules,
}

/// Workload management on this node.
#[derive(Debug, Default)]
pub struct Workload {
    dir: Option<PathBuf>,
    kept: RwLock<Arc<Kept>>,
    /// Held while the file is changed.
    changing: Mutex<()>,
    tallies: Mutex<HashMap<String, Arc<Tally>>>,
    pub(super) jobs: Mutex<Jobs>,
    pub(super) pressure: Mutex<Pressure>,
    /// The searches that this node let in, by who shares their limit on each node.
    pub(super) here: Mutex<Permits>,
    /// The searches of the cluster whose shared limit this node counts.
    pub(super) shared: Mutex<Permits>,
    cluster: OnceLock<Weak<Cluster>>,
}

fn read(dir: &Path) -> io::Result<Kept> {
    match edgewit_core::atomic_file::read(&dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|err| io::Error::other(format!("{FILE} is damaged: {err}"))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Kept::default()),
        Err(err) => Err(err),
    }
}

/// `mutex`, locked.
pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Workload {
    /// What is kept in `dir`.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed.
    pub fn load(dir: &Path) -> io::Result<Self> {
        Ok(Self {
            dir: Some(dir.to_owned()),
            kept: RwLock::new(Arc::new(read(dir)?)),
            ..Self::default()
        })
    }

    /// Reads the file again, after the cluster manager published a new one.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed.
    pub fn reload(&self) -> io::Result<()> {
        if let Some(dir) = &self.dir {
            self.replace(read(dir)?);
        }
        Ok(())
    }

    /// Takes the cluster that this node is in, whose nodes share limits.
    pub(crate) fn follow(&self, cluster: Option<&Arc<Cluster>>) {
        if let Some(cluster) = cluster {
            self.cluster.get_or_init(|| Arc::downgrade(cluster));
        }
    }

    pub(super) fn cluster(&self) -> Option<Arc<Cluster>> {
        self.cluster.get()?.upgrade()
    }

    #[must_use]
    pub fn kept(&self) -> Arc<Kept> {
        Arc::clone(&self.kept.read().unwrap_or_else(PoisonError::into_inner))
    }

    fn replace(&self, kept: Kept) {
        lock(&self.tallies).retain(|id, _| id == DEFAULT_GROUP || kept.groups.get(id).is_some());
        *self.kept.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(kept);
    }

    /// Applies `edit` and stores what it leaves, unless it fails: its answer.
    ///
    /// # Errors
    ///
    /// Those of `edit`, and a failure to write.
    pub(super) fn change<T>(
        &self,
        edit: impl FnOnce(&mut Kept) -> Result<T, IndexError>,
    ) -> Result<T, IndexError> {
        let _changing = lock(&self.changing);
        let mut kept = (*self.kept()).clone();
        let answer = edit(&mut kept)?;
        if let Some(dir) = &self.dir {
            let bytes = serde_json::to_vec(&kept).map_err(io::Error::other)?;
            edgewit_core::atomic_file::write(dir, FILE, &bytes)?;
        }
        self.replace(kept);
        Ok(answer)
    }

    pub(super) fn group(&self, id: &str) -> Option<Group> {
        self.kept().groups.get(id).cloned()
    }

    /// The counts of the group `id`, or of the searches without a group when there is no such group.
    pub(super) fn tally(&self, id: &str) -> Arc<Tally> {
        let known = self.kept().groups.get(id).is_some();
        let id = if known { id } else { DEFAULT_GROUP };
        Arc::clone(lock(&self.tallies).entry(id.to_owned()).or_default())
    }

    /// What this node counted of every group.
    #[must_use]
    pub fn counts(&self) -> BTreeMap<String, Counts> {
        let kept = self.kept();
        let ids = kept.groups.iter().map(|group| group.id.as_str());
        ids.chain([DEFAULT_GROUP])
            .map(|id| (id.to_owned(), *self.tally(id).counts()))
            .collect()
    }
}

#[cfg(test)]
mod tests;
