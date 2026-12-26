//! The cluster settings of asynchronous searches, with OpenSearch's names and defaults.

use std::time::Duration;

use edgewit_core::units;

use crate::{cluster_settings::Store, error::OpenSearchError};

/// The longest `keep_alive`.
pub const KEEP_ALIVE: &str = "plugins.asynchronous_search.max_keep_alive";
/// How long a search may run.
pub const RUNNING_TIME: &str = "plugins.asynchronous_search.max_search_running_time";
/// The longest `wait_for_completion_timeout` of a new search.
pub const WAIT: &str = "plugins.asynchronous_search.max_wait_for_completion_timeout";
/// How many searches one node runs at a time.
pub const CONCURRENT: &str = "plugins.asynchronous_search.node_concurrent_running_searches";
/// Whether the error of a search that failed is kept, as a result is.
pub const KEEP_FAILURES: &str = "plugins.asynchronous_search.persist_search_failures";

fn time(settings: &Store, name: &str) -> Duration {
    let value = units::time_value(name, &settings.value(name));
    value.ok().flatten().unwrap_or_default()
}

/// How long a search may run.
#[must_use]
pub fn running_time(settings: &Store) -> Duration {
    time(settings, RUNNING_TIME)
}

/// How many searches may run at a time.
#[must_use]
pub fn concurrent(settings: &Store) -> usize {
    settings.value(CONCURRENT).parse().unwrap_or(usize::MAX)
}

/// Checks that `asked`, a [`KEEP_ALIVE`] or a [`WAIT`], is no longer than `setting` allows.
///
/// # Errors
///
/// OpenSearch's 400 that names the setting.
pub fn check(settings: &Store, setting: &str, asked: Duration) -> Result<(), OpenSearchError> {
    let most = time(settings, setting);
    if asked <= most {
        return Ok(());
    }
    let what = if setting == WAIT {
        "Wait for completion timeout"
    } else {
        "Keep alive"
    };
    Err(OpenSearchError::illegal_argument(format!(
        "{what} for asynchronous search ({}) is too large. It must be less than ({}).This limit can be set by \
         changing the [{setting}] cluster level setting.",
        asked.as_millis(),
        text(most)
    )))
}

/// `time` as OpenSearch writes it, such as `1.5m`.
#[must_use]
pub fn text(time: Duration) -> String {
    units::nanos_text(u64::try_from(time.as_nanos()).unwrap_or(u64::MAX))
}
