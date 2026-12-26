//! The indexing slow log: a line for each document that took too long to write to its primary.

use std::time::Duration;

use super::{Line, compact, took_text};
use crate::{
    analysis::filter::letters::truncate,
    catalog::IndexMeta,
    settings::slow_logs::{Phase, SourceShown, Thresholds},
    wal::{Op, Record},
};

/// When and how the writes of an index are logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlowWrites {
    thresholds: Thresholds,
    source: SourceShown,
    /// `[name/uuid]`.
    index: String,
}

impl SlowWrites {
    /// The slow log of `meta`'s writes, if it has one.
    #[must_use]
    pub fn of(meta: &IndexMeta) -> Option<Self> {
        Some(Self {
            thresholds: meta.settings.slow_log(Phase::Index)?,
            source: meta.settings.slow_log_source(),
            index: format!("[{}/{}]", meta.name, meta.uuid),
        })
    }

    /// The line for `record`, if writing it in `took` was too slow; none for a delete, as in OpenSearch.
    #[must_use]
    pub fn line(&self, record: &Record, took: Duration) -> Option<Line> {
        let level = self.thresholds.level(took)?;
        if record.op != Op::Index {
            return None;
        }
        let mut line = format!(
            "{} {}, id[{}], routing[{}]",
            self.index,
            took_text(took),
            record.id,
            record.routing.as_deref().unwrap_or_default()
        );
        let source = record.source.as_deref().filter(|_| self.source.length > 0);
        if let Some(source) = source {
            let shown = if self.source.reformatted {
                truncate(&compact(source), self.source.length)
            } else {
                truncate(source, self.source.length)
            };
            line.push_str(", source[");
            line.push_str(shown.trim());
            line.push(']');
        }
        Some(Line::new(Phase::Index, level, &line))
    }
}
