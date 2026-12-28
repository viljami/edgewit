//! Searches and counts on rollup indices (ADR 0393): rewritten once, for whichever nodes run them.

use std::sync::atomic::{AtomicBool, Ordering};

use edgewit_core::{
    engine::Engine,
    error::IndexError,
    rollup::{self, Job},
    search::{
        query::Query,
        request::{self, SearchRequest},
    },
};

/// Whether rollup jobs run.
pub const JOBS: &str = "plugins.rollup.enabled";
/// Whether a search on a rollup index is one: without it the documents of the index are searched as they are.
pub const REWRITES: &str = "plugins.rollup.search.enabled";
/// Whether such a search reads every job that can answer it, and not only the one with the widest interval.
pub const ALL_JOBS: &str = "plugins.rollup.search.search_all_jobs";

static IS_REWRITTEN: AtomicBool = AtomicBool::new(true);
static READS_ALL: AtomicBool = AtomicBool::new(false);

/// Sets what the settings say, each read with `is_on`.
pub(crate) fn set(is_on: impl Fn(&str) -> bool) {
    IS_REWRITTEN.store(is_on(REWRITES), Ordering::Relaxed);
    READS_ALL.store(is_on(ALL_JOBS), Ordering::Relaxed);
}

/// Rewrites `parsed`, the search of `raw` on the indices of `index`, if one of them is a rollup index. The body to send to
/// other nodes instead, when it changes.
///
/// # Errors
///
/// What a rollup search refuses, and a job registry that cannot be read.
pub(crate) fn rewrite(
    engine: &Engine,
    index: &str,
    parsed: &mut SearchRequest,
    raw: &[u8],
) -> Result<Option<Vec<u8>>, IndexError> {
    if !IS_REWRITTEN.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let catalog = engine.catalog();
    let names = catalog.resolve(index).unwrap_or_default();
    let metas: Vec<_> = names.iter().filter_map(|name| catalog.get(name)).collect();
    if !metas.iter().any(|meta| meta.settings.rollup_index) {
        return Ok(None);
    }
    let entries = engine.rollups().list()?;
    let jobs: Vec<Job> = entries.into_iter().map(|entry| entry.job).collect();
    let metas: Vec<_> = metas.iter().collect();
    rollup::search::rewrite(
        &metas,
        &jobs,
        parsed,
        raw,
        READS_ALL.load(Ordering::Relaxed),
    )
}

/// The body and the query of the count of `raw` on the indices of `index`, when they change.
///
/// # Errors
///
/// Those of [`rewrite`].
pub(crate) fn count(
    engine: &Engine,
    index: &str,
    raw: &[u8],
) -> Result<Option<(Vec<u8>, Query)>, IndexError> {
    let node = request::body(raw)?;
    let mut parsed = request::search(node.as_ref(), None, Some(0))?;
    let rewritten = rewrite(engine, index, &mut parsed, raw)?;
    Ok(rewritten.map(|raw| (raw, parsed.query)))
}
