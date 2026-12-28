//! The slow logs (ADR 0286): searches and writes that took longer than their index allows, in the words of OpenSearch's
//! `index_search_slowlog.log` and `index_indexing_slowlog.log`. They go to the server's log, each under the name of its
//! OpenSearch logger.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/logs/#slow-logs>

pub mod requests;
pub mod searches;
pub mod writes;

use std::time::Duration;

use tracing::Level;

use crate::{settings::slow_logs::Phase, units::nanos_text};

/// The start of the slow logs' names, which the server logs whatever its level is.
pub const TARGETS: [&str; 3] = [
    "index.search.slowlog",
    "index.indexing.slowlog",
    "cluster.search.request.slowlog",
];

/// A line of a slow log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    phase: Phase,
    level: Level,
    message: String,
}

impl Line {
    fn new(phase: Phase, level: Level, message: &str) -> Self {
        Self {
            phase,
            level,
            message: one_line(message),
        }
    }

    /// Writes it to the server's log, under the name of its phase's logger.
    pub fn write(&self) {
        /// One arm for each level: tracing needs both as constants.
        macro_rules! log {
            ($target:literal) => {
                match self.level {
                    Level::WARN => tracing::warn!(target: $target, "{}", self.message),
                    Level::INFO => tracing::info!(target: $target, "{}", self.message),
                    Level::DEBUG => tracing::debug!(target: $target, "{}", self.message),
                    _ => tracing::trace!(target: $target, "{}", self.message),
                }
            };
        }
        match self.phase {
            Phase::Query => log!("index.search.slowlog.query"),
            Phase::Fetch => log!("index.search.slowlog.fetch"),
            Phase::Index => log!("index.indexing.slowlog.index"),
            Phase::Request => log!("cluster.search.request.slowlog"),
        }
    }
}

/// `text` with its control characters escaped, so that an id or a source cannot start a line of its own.
fn one_line(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() {
            line.extend(c.escape_default());
        } else {
            line.push(c);
        }
    }
    line
}

/// `took[1.5ms], took_millis[1]`.
fn took_text(took: Duration) -> String {
    let nanos = u64::try_from(took.as_nanos()).unwrap_or(u64::MAX);
    format!(
        "took[{}], took_millis[{}]",
        nanos_text(nanos),
        took.as_millis()
    )
}

/// The JSON `text` without the spaces between its parts.
fn compact(text: &str) -> String {
    let mut compact = String::with_capacity(text.len());
    let (mut quoted, mut escaped) = (false, false);
    for c in text.chars() {
        if quoted {
            quoted = escaped || c != '"';
            escaped = !escaped && c == '\\';
        } else if c.is_ascii_whitespace() {
            continue;
        } else {
            quoted = c == '"';
        }
        compact.push(c);
    }
    compact
}

#[cfg(test)]
mod tests;
