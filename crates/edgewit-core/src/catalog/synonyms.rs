//! The synonyms sets of the catalog and the indices that use them (ADR 0161). The sets have a file of their own; the
//! analyzers of the indices are built from both.

use std::{
    io,
    path::Path,
    sync::{Arc, Mutex},
};

use super::{Catalog, IndexMeta, Indices, lock};
use crate::{
    analysis::{definitions::Definitions, differences::Differences, registry::Analyzers},
    error::IndexError,
    synonyms::Sets,
};

/// The sets as they are now. Change them only with the indices locked.
#[derive(Debug, Default)]
pub(super) struct Synonyms(Mutex<Arc<Sets>>);

/// What a change of a set did.
#[derive(Debug)]
pub struct Changed<T> {
    pub result: T,
    /// The indices that use the set, which search with the new rules from now on.
    pub indices: Vec<String>,
}

impl Synonyms {
    fn current(&self) -> Arc<Sets> {
        Arc::clone(&lock(&self.0))
    }

    /// Reads the file again, for `indices` just read from theirs.
    pub(super) fn reload(&self, data_dir: &Path, indices: &mut Indices) -> io::Result<()> {
        let sets = Arc::new(Sets::load(data_dir)?);
        fit(indices, &sets);
        *lock(&self.0) = sets;
        Ok(())
    }
}

impl Catalog {
    /// The synonyms sets.
    #[must_use]
    pub fn synonyms(&self) -> Arc<Sets> {
        self.synonyms.current()
    }

    /// Applies `change` to the set `name` and builds the analyzers of the indices that use it again, or changes nothing.
    ///
    /// # Errors
    ///
    /// The error `change` returns, `illegal_argument_exception` for rules that an index cannot use and when an index uses
    /// a set that is gone, or `i_o_exception`.
    pub fn change_synonyms<T>(
        &self,
        name: &str,
        change: impl FnOnce(&mut Sets) -> Result<T, IndexError>,
    ) -> Result<Changed<T>, IndexError> {
        let mut indices = self.lock();
        let mut sets = Sets::clone(&self.synonyms());
        let result = change(&mut sets)?;
        let sets = Arc::new(sets);
        let mut next = indices.clone();
        let mut users = Vec::new();
        let mut shared = Vec::new();
        for meta in next.values_mut() {
            let names = meta.settings.analysis.set_names();
            if names.contains(name) {
                users.push(meta.name.clone());
                if sets.contains(name) {
                    read(meta, &sets, &mut shared).map_err(|cause| {
                        IndexError::illegal_argument(format!(
                            "the index [{}] cannot use these rules of the synonyms set [{name}]: {}",
                            meta.name, cause.reason
                        ))
                        .with_caused_by(cause)
                    })?;
                }
            } else if !names.is_empty() {
                meta.settings.analysis.read_from(&sets);
            }
        }
        if !users.is_empty() && !sets.contains(name) {
            return Err(IndexError::illegal_argument(format!(
                "the synonyms set [{name}] cannot be deleted while these indices use it: [{}]",
                users.join(", ")
            )));
        }
        sets.save(&self.dir)?;
        *indices = next;
        *lock(&self.synonyms.0) = sets;
        Ok(Changed {
            result,
            indices: users,
        })
    }
}

impl Catalog {
    /// Has the updateable analyzers of the index `name` read their files again, or changes nothing. Gives the index as
    /// it is now.
    ///
    /// # Errors
    ///
    /// `index_not_found_exception`, and the errors of an analyzer that cannot be built.
    pub(crate) fn refresh_analyzers(&self, name: &str) -> Result<IndexMeta, IndexError> {
        let mut indices = self.lock();
        let mut meta = indices
            .get(name)
            .cloned()
            .ok_or_else(|| IndexError::not_found(name))?;
        meta.refresh_analyzers()?;
        indices.insert(name.to_owned(), meta.clone());
        Ok(meta)
    }
}

/// Has the new and the changed indices of `next` read `sets`.
///
/// # Errors
///
/// `illegal_argument_exception` for a set that does not exist, and those of [`Analyzers::build`].
pub(super) fn bind(
    before: &Indices,
    next: &mut Indices,
    sets: &Arc<Sets>,
) -> Result<(), IndexError> {
    let mut shared = Vec::new();
    for meta in next.values_mut() {
        let analysis = &meta.settings.analysis;
        let names = analysis.set_names();
        if names.is_empty() {
            continue;
        }
        let changed = before
            .get(&meta.name)
            .is_none_or(|old| old.settings.analysis != *analysis);
        if let Some(missing) = names.iter().find(|name| changed && !sets.contains(name)) {
            return Err(IndexError::illegal_argument(format!(
                "the synonyms set [{missing}] does not exist: create it first with PUT /_synonyms/{missing}"
            )));
        }
        if !analysis.reads(sets) {
            if shared.is_empty() {
                let bound = before.values();
                let bound = bound.filter(|old| old.settings.analysis.reads(sets));
                shared = bound.map(Shared::of).collect();
            }
            read(meta, sets, &mut shared)?;
        }
    }
    Ok(())
}

/// Has the stored `indices` read `sets`. One that cannot has no synonyms, and the log says so: a restored global state may
/// have changed a set that it uses.
fn fit(indices: &mut Indices, sets: &Arc<Sets>) {
    let mut shared = Vec::new();
    for meta in indices.values_mut() {
        for name in meta.settings.analysis.set_names() {
            if !sets.contains(&name) {
                tracing::warn!(
                    "index [{}]: the synonyms set [{name}] does not exist",
                    meta.name
                );
            }
        }
        if meta.settings.analysis.set_names().is_empty() {
            continue;
        }
        if let Err(err) = read(meta, sets, &mut shared) {
            tracing::warn!(
                "index [{}] searches without its synonyms: {}",
                meta.name,
                err.reason
            );
        }
    }
}

/// The analyzers of an index, for others with the same definitions, such as the backing indices of a data stream.
struct Shared {
    definitions: Definitions,
    differences: Differences,
    analyzers: Arc<Analyzers>,
}

impl Shared {
    fn of(meta: &IndexMeta) -> Self {
        Self {
            definitions: meta.settings.analysis.clone(),
            differences: meta.settings.limits.differences(),
            analyzers: Arc::clone(&meta.mappings.analyzers),
        }
    }

    fn fits(&self, meta: &IndexMeta) -> bool {
        self.definitions == meta.settings.analysis
            && self.differences == meta.settings.limits.differences()
    }
}

/// Builds the analyzers of `meta` with the rules in `sets`, or takes them from `shared`, which gets those that are new.
fn read(
    meta: &mut IndexMeta,
    sets: &Arc<Sets>,
    shared: &mut Vec<Shared>,
) -> Result<(), IndexError> {
    meta.settings.analysis.read_from(sets);
    if let Some(same) = shared.iter().find(|shared| shared.fits(meta)) {
        return meta.mappings.bind(&same.analyzers);
    }
    meta.read_synonyms()?;
    shared.push(Shared::of(meta));
    Ok(())
}

#[cfg(test)]
mod tests;
