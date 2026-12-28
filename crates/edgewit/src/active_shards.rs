//! `wait_for_active_shards` on writes (ADR 0024): how many copies of the shard, the primary included, must be active
//! before a write goes ahead. Waits up to the write's `timeout` (one minute by default), then fails with OpenSearch's
//! `unavailable_shards_exception`. A write that does not say it waits for as many as its index says, which is only the
//! primary by default. A write still reaches every in-sync replica
//! before it is acknowledged, as in OpenSearch.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/index-document/>

use std::{
    thread,
    time::{Duration, Instant},
};

use edgewit_core::{catalog::IndexMeta, error::IndexError, settings::ActiveCopies, shard::Shard};

use crate::{error::OpenSearchError, params};

/// How long a write waits by default.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
/// How often a waiting write looks again.
const POLL: Duration = Duration::from_millis(50);

/// How long a write waits for its shard: its `timeout` parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WriteTimeout {
    pub limit: Duration,
    /// The parameter as given, for the error.
    pub shown: String,
}

impl WriteTimeout {
    /// The last `timeout` parameter; `-1` does not wait, as in OpenSearch.
    pub(crate) fn parse(query: &[(String, String)]) -> Result<Self, OpenSearchError> {
        params::time_value(query, "timeout")?;
        let given = params::last(query, "timeout");
        Ok(Self {
            limit: given.map_or(DEFAULT_TIMEOUT, |given| {
                params::duration(given).unwrap_or_default()
            }),
            shown: given.unwrap_or("1m").to_owned(),
        })
    }
}

/// The copies a write waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActiveShards {
    wanted: Wanted,
    timeout: WriteTimeout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    All,
    Count(u64),
    /// As many as `index.write.wait_for_active_shards` says (ADR 0287).
    Setting,
}

impl Wanted {
    /// What is wanted on the index `meta`.
    fn on(self, meta: &IndexMeta) -> Self {
        match (self, meta.settings.active_copies()) {
            (Self::Setting, ActiveCopies::All) => Self::All,
            (Self::Setting, ActiveCopies::Count(count)) => Self::Count(count.into()),
            (given, _) => given,
        }
    }
}

/// The copies that a `wait_for_active_shards` of `value` waits for; none for `all`.
///
/// # Errors
///
/// A 400 when it is neither `all` nor a count.
pub(crate) fn copies(value: &str) -> Result<Option<u64>, OpenSearchError> {
    if value == "all" {
        return Ok(None);
    }
    let count: i32 = value.parse().map_err(|_| {
        IndexError::illegal_argument(format!("cannot parse ActiveShardCount[{value}]"))
            .with_caused_by(IndexError::number_format(value))
    })?;
    if count < 0 {
        return Err(OpenSearchError::illegal_argument(
            "shard count cannot be a negative value",
        ));
    }
    Ok(Some(count.unsigned_abs().into()))
}

impl ActiveShards {
    /// The last `wait_for_active_shards` and `timeout` parameters, with OpenSearch's errors for bad values.
    pub(crate) fn parse(query: &[(String, String)]) -> Result<Self, OpenSearchError> {
        let timeout = WriteTimeout::parse(query)?;
        let wanted = match params::last(query, "wait_for_active_shards") {
            None => Wanted::Setting,
            Some(value) => copies(value)?.map_or(Wanted::All, Wanted::Count),
        };
        Ok(Self { wanted, timeout })
    }

    /// Waits until enough copies of `shard` of `meta` are active.
    ///
    /// # Errors
    ///
    /// `unavailable_shards_exception` once the timeout passes first.
    pub(crate) fn wait(&self, meta: &IndexMeta, shard: &Shard) -> Result<(), IndexError> {
        let copies = 1 + u64::from(meta.settings.number_of_replicas);
        let (needed, shown) = match self.wanted.on(meta) {
            Wanted::Count(count) => (count, count.to_string()),
            _ => (copies, "ALL".to_owned()),
        };
        let started = Instant::now();
        loop {
            let have = shard.active_copies();
            if have >= needed {
                return Ok(());
            }
            if started.elapsed() >= self.timeout.limit {
                let number = shard.number();
                return Err(IndexError {
                    reason: format!(
                        "[{}][{number}] Not enough active copies to meet shard count of [{shown}] (have {have}, \
                         needed {needed}). Timeout: [{}]",
                        meta.name, self.timeout.shown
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
