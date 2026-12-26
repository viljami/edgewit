//! Process-wide logging to stderr at `log.level` (ADR 0003). `RUST_LOG` is deliberately not read: `log.level` is the
//! one source of truth for verbosity (spec §6). The slow logs of indices have levels of their own and are always
//! written (ADR 0286).

use edgewit_core::slow_log;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{
    filter::Targets, fmt::MakeWriter, layer::SubscriberExt, util::SubscriberInitExt,
};

use crate::config::Level;

/// Installs the global subscriber. Call once, after the configuration has loaded.
pub fn init(level: Level) {
    init_to(level, std::io::stderr);
}

/// As [`init`], writing to `writer`.
pub fn init_to<W>(level: Level, writer: W)
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    tracing_subscriber::fmt()
        .with_writer(writer)
        .with_max_level(LevelFilter::TRACE)
        .finish()
        .with(logged(level))
        .init();
}

/// What is logged at `level`.
fn logged(level: Level) -> Targets {
    let slow = slow_log::TARGETS.map(|target| (target, LevelFilter::TRACE));
    Targets::new()
        .with_default(tracing_level(level))
        .with_targets(slow)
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
