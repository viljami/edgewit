//! How often this node compiled scripts, for `script` and `script_cache` of `_nodes/stats`.

use std::{
    collections::BTreeMap,
    sync::{LazyLock, Mutex, MutexGuard, PoisonError},
};

use serde_json::{Value, json};

use super::For;

/// How many scripts of a context were compiled, and how many of them made room for others.
#[derive(Debug, Default, Clone, Copy)]
struct Count {
    compiled: u64,
    evicted: u64,
}

impl Count {
    /// As `_nodes/stats` shows it. Edgewit has no limit on compilations that could be reached.
    fn shown(self) -> Value {
        json!({
            "compilations": self.compiled,
            "cache_evictions": self.evicted,
            "compilation_limit_triggered": 0,
        })
    }
}

static COUNTS: LazyLock<Mutex<BTreeMap<&str, Count>>> = LazyLock::new(Mutex::default);

fn counts() -> MutexGuard<'static, BTreeMap<&'static str, Count>> {
    COUNTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Counts a script compiled for `context`.
pub(super) fn compiled(context: For) {
    counts().entry(context.name()).or_default().compiled += 1;
}

/// Counts a script of `context` that made room for another.
pub(super) fn evicted(context: For) {
    counts().entry(context.name()).or_default().evicted += 1;
}

/// `script` of `_nodes/stats`: the counts of all contexts together.
#[must_use]
pub fn sum() -> Value {
    let add = |sum: Count, count: &Count| Count {
        compiled: sum.compiled + count.compiled,
        evicted: sum.evicted + count.evicted,
    };
    counts().values().fold(Count::default(), add).shown()
}

/// `script_cache` of `_nodes/stats`: the sum, and the counts of each context.
#[must_use]
pub fn by_context() -> Value {
    let sum = sum();
    let counts = counts();
    let mut names = For::ALL.map(For::name);
    names.sort_unstable();
    let contexts = names.map(|name| {
        let mut shown = counts.get(name).copied().unwrap_or_default().shown();
        shown["context"] = name.into();
        shown
    });
    json!({"sum": sum, "contexts": contexts})
}

#[cfg(test)]
mod tests;
