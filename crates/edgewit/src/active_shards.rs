//! `wait_for_active_shards` on writes (ADR 0024): how many copies of the shard, the primary included, must be active
//! before a write goes ahead. Waits up to the write's `timeout` (one minute by default), then fails with OpenSearch's
//! `unavailable_shards_exception`. The default, 1, needs only the primary. A write still reaches every in-sync replica
//! before it is acknowledged, as in OpenSearch.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/index-document/>

use std::{
    thread,
    time::{Duration, Instant},
};

use edgewit_core::{catalog::IndexMeta, error::IndexError, shard::Shard};

use crate::{error::OpenSearchError, params};

/// How long a write waits by default.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
/// How often a waiting write looks again.
const POLL: Duration = Duration::from_millis(50);

/// The copies a write waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActiveShards {
    wanted: Wanted,
    timeout: Duration,
    /// The `timeout` as given, for the error.
    shown: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    All,
    Count(u64),
}

impl ActiveShards {
    /// The last `wait_for_active_shards` and `timeout` parameters, with OpenSearch's errors for bad values.
    pub(crate) fn parse(query: &[(String, String)]) -> Result<Self, OpenSearchError> {
        params::time_value(query, "timeout")?;
        let wanted = match params::last(query, "wait_for_active_shards") {
            None | Some("index-setting") => Wanted::Count(1),
            Some(value) if value.eq_ignore_ascii_case("all") => Wanted::All,
            Some(value) => match value.parse::<i64>() {
                Ok(count) if count < 0 => {
                    return Err(OpenSearchError::illegal_argument(
                        "shard count cannot be a negative value",
                    ));
                }
                Ok(count) => Wanted::Count(count.unsigned_abs()),
                Err(_) => {
                    return Err(OpenSearchError::illegal_argument(format!(
                        "For input string: \"{value}\""
                    )));
                }
            },
        };
        let given = params::last(query, "timeout");
        Ok(Self {
            wanted,
            timeout: given.and_then(params::duration).unwrap_or(DEFAULT_TIMEOUT),
            shown: given.unwrap_or("1m").to_owned(),
        })
    }

    /// Waits until enough copies of `shard` of `meta` are active.
    ///
    /// # Errors
    ///
    /// `unavailable_shards_exception` once the timeout passes first.
    pub(crate) fn wait(&self, meta: &IndexMeta, shard: &Shard) -> Result<(), IndexError> {
        let (needed, shown) = match self.wanted {
            Wanted::All => (
                1 + u64::from(meta.settings.number_of_replicas),
                "ALL".to_owned(),
            ),
            Wanted::Count(count) => (count, count.to_string()),
        };
        let started = Instant::now();
        loop {
            let have = shard.active_copies();
            if have >= needed {
                return Ok(());
            }
            if started.elapsed() >= self.timeout {
                let number = shard.number();
                return Err(IndexError {
                    reason: format!(
                        "[{}][{number}] Not enough active copies to meet shard count of [{shown}] (have {have}, \
                         needed {needed}). Timeout: [{}]",
                        meta.name, self.shown
                    ),
                    ..IndexError::shard_unavailable(&meta.name, number)
                });
            }
            thread::sleep(POLL);
        }
    }
}

#[cfg(test)]
mod tests;
