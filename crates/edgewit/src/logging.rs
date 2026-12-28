//! Process-wide logging to stderr at `log.level` (ADR 0003). `RUST_LOG` is deliberately not read: `log.level` is the
//! one source of truth for verbosity (spec §6). The slow logs of indices have levels of their own and are always
//! written (ADR 0286). The cluster settings `logger.*` change the levels while the node runs (ADR 0455).

use std::sync::{Mutex, OnceLock, PoisonError};

use edgewit_core::slow_log;
use serde_json::Value;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{
    filter::Targets, fmt::MakeWriter, layer::SubscriberExt, reload, util::SubscriberInitExt,
};

use crate::config::Level;

pub(crate) mod loggers;
pub mod requests;

/// The levels that the settings give parts of the server, by their target; that of all other parts has no name.
type Levels = Vec<(String, LevelFilter)>;

/// Puts other levels in effect.
type Change = Box<dyn Fn(&Levels) + Send + Sync>;

static CHANGE: OnceLock<Change> = OnceLock::new();

/// The levels in effect.
static LEVELS: Mutex<Levels> = Mutex::new(Vec::new());

/// Installs the global subscriber. Call once, after the configuration has loaded.
pub fn init(level: Level) {
    init_to(level, std::io::stderr);
}

/// As [`init`], writing to `writer`.
pub fn init_to<W>(level: Level, writer: W)
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let (targets, handle) = reload::Layer::new(logged(level, &Vec::new()));
    tracing_subscriber::fmt()
        .with_writer(writer)
        .with_max_level(LevelFilter::TRACE)
        .finish()
        .with(targets)
        .init();
    let change = move |levels: &Levels| {
        // It fails only once the subscriber is gone.
        let _ = handle.reload(logged(level, levels));
    };
    let _ = CHANGE.set(Box::new(change));
}

/// Logs what the `logger.*` among the cluster `settings` ask for, of which later ones win.
pub(crate) fn follow<'a>(settings: impl Iterator<Item = (&'a String, &'a Value)>) {
    let wanted: Levels = settings
        .filter_map(|(name, value)| loggers::read(name, value.as_str()?))
        .collect();
    let mut levels = LEVELS.lock().unwrap_or_else(PoisonError::into_inner);
    if *levels != wanted {
        if let Some(change) = CHANGE.get() {
            change(&wanted);
        }
        *levels = wanted;
    }
}

/// What is logged at `level`, but for the parts with `levels` of their own.
fn logged(level: Level, levels: &Levels) -> Targets {
    let slow = slow_log::TARGETS.map(|target| (target, LevelFilter::TRACE));
    let of_all = levels.iter().rfind(|(target, _)| target.is_empty());
    let default = of_all.map_or_else(|| tracing_level(level).into(), |(_, level)| *level);
    let own = levels.iter().filter(|(target, _)| !target.is_empty());
    Targets::new()
        .with_default(default)
        .with_targets(slow)
        .with_targets(own.map(|(target, level)| (target.clone(), *level)))
}

fn tracing_level(level: Level) -> tracing::Level {
    match level {
        Level::Error => tracing::Level::ERROR,
        Level::Warn => tracing::Level::WARN,
        Level::Info => tracing::Level::INFO,
        Level::Debug => tracing::Level::DEBUG,
        Level::Trace => tracing::Level::TRACE,
    }
}

#[cfg(test)]
mod tests;
