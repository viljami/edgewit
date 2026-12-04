//! Process-wide logging to stderr at `log.level` (ADR 0003). `RUST_LOG` is deliberately not read: `log.level` is the
//! one source of truth for verbosity (spec §6).

use crate::config::Level;

/// Installs the global subscriber. Call once, after the configuration has loaded.
pub fn init(level: Level) {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(tracing_level(level))
        .init();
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
