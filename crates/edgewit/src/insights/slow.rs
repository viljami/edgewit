//! The search request slow log (ADR 0444): which searches took so long that the cluster's settings want them logged.

use std::sync::{PoisonError, RwLock};

use edgewit_core::{
    settings::slow_logs::{Phase, Thresholds},
    slow_log::requests::Search,
};
use serde_json::Value;

use super::Asked;
use crate::opaque_id;

/// The levels' lowest, and from how long on a search is logged at each.
pub(crate) const LEVEL: &str = "cluster.search.request.slowlog.level";
pub(crate) const WARN: &str = "cluster.search.request.slowlog.threshold.warn";
pub(crate) const INFO: &str = "cluster.search.request.slowlog.threshold.info";
pub(crate) const DEBUG: &str = "cluster.search.request.slowlog.threshold.debug";
pub(crate) const TRACE: &str = "cluster.search.request.slowlog.threshold.trace";

/// When this node logs a search; `None` when it never does, as by default.
static LOGGED: RwLock<Option<Thresholds>> = RwLock::new(None);

/// Puts the settings, each read with `value`, in effect.
pub(crate) fn set(value: impl Fn(&str) -> String) {
    let thresholds = Thresholds::of(Phase::Request, |name| Some(value(name)));
    *LOGGED.write().unwrap_or_else(PoisonError::into_inner) = thresholds;
}

/// Logs the search `asked` if it took too long for its `answer`.
pub(super) fn log(asked: &Asked, answer: &Value) {
    let took = asked.since.elapsed();
    let logged = LOGGED.read().unwrap_or_else(PoisonError::into_inner);
    let Some(level) = logged.as_ref().and_then(|logged| logged.level(took)) else {
        return;
    };
    drop(logged);
    let shards = &answer["_shards"];
    let id = opaque_id::current();
    let search = Search {
        took,
        total: total(answer),
        search_type: asked.search_type(),
        shards: ["total", "successful", "skipped", "failed"]
            .map(|part| shards[part].as_u64().unwrap_or_default()),
        indices: &asked.indices,
        source: &asked.source,
        id: id.as_deref(),
    };
    search.line(level).write();
}

/// The matches that `answer` counts, and whether there may be more.
fn total(answer: &Value) -> Option<(u64, bool)> {
    let total = &answer["hits"]["total"];
    let counted = total["value"].as_u64().or_else(|| answer["count"].as_u64());
    counted.map(|counted| (counted, total["relation"] == "gte"))
}

#[cfg(test)]
mod tests;
