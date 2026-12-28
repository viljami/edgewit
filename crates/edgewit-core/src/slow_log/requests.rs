//! The search request slow log (ADR 0444): a line for each search that took too long as a whole, on all its shards.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/logs/#search-request-slow-logs>

use std::time::Duration;

use tracing::Level;

use super::{Line, compact, took_text};
use crate::settings::slow_logs::Phase;

/// A search that ended, as the slow log tells of it.
#[derive(Debug, Clone, Copy)]
pub struct Search<'a> {
    pub took: Duration,
    /// Its matches, and whether there may be more; `None` when they were not counted.
    pub total: Option<(u64, bool)>,
    pub search_type: &'a str,
    /// How many shards it was for, and how many of them answered, were passed over and failed.
    pub shards: [u64; 4],
    /// The indices as the request names them.
    pub indices: &'a str,
    /// The body as it was sent.
    pub source: &'a [u8],
    /// The client's `X-Opaque-Id`.
    pub id: Option<&'a str>,
}

impl Search<'_> {
    /// Its line at `level`. As in OpenSearch, no comma follows matches that were not counted nor a client's id.
    #[must_use]
    pub fn line(&self, level: Level) -> Line {
        let total = match self.total {
            Some((total, false)) => format!("total_hits[{total} hits], "),
            Some((total, true)) => format!("total_hits[{total}+ hits], "),
            None => "total_hits[-1]".to_owned(),
        };
        let id = self
            .id
            .map_or_else(|| "id[], ".to_owned(), |id| format!("id[{id}]"));
        let [all, successful, skipped, failed] = self.shards;
        let message = format!(
            "{}, phase_took_millis[{{expand=0, query={}, fetch=0}}], {total}search_type[{}], \
             shards[{{total:{all}, successful:{successful}, skipped:{skipped}, failed:{failed}}}], indices[{}], \
             source[{}], {id}request_id[]",
            took_text(self.took),
            self.took.as_millis(),
            self.search_type,
            self.indices.replace(',', ", "),
            compact(&String::from_utf8_lossy(self.source)),
        );
        Line::new(Phase::Request, level, &message)
    }
}

#[cfg(test)]
mod tests;
