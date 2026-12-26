//! The cluster settings of the Search Relevance Workbench that Edgewit has: `plugins.search_relevance.*`.

use edgewit_core::units;

use crate::node::Node;

/// Whether the workbench can be used.
pub const ENABLED: &str = "plugins.search_relevance.workbench_enabled";

/// How many queries a query set has at most.
pub const MOST_QUERIES: &str = "plugins.search_relevance.query_set.maximum";

/// Whether experiments run on schedules.
pub const SCHEDULES: &str = "plugins.search_relevance.scheduled_experiments_enabled";

/// How long a scheduled run takes at most, and the time between two runs at least.
pub const SCHEDULE_TIMEOUT: &str = "plugins.search_relevance.scheduled_experiments_timeout";
pub const SCHEDULE_INTERVAL: &str =
    "plugins.search_relevance.scheduled_experiments_minimum_interval";

/// Whether the numbers can be read.
pub const STATS: &str = "plugins.search_relevance.stats_enabled";

/// The time that the setting `name` has now, in milliseconds.
pub(super) fn millis(node: &Node, name: &str) -> i64 {
    let time = units::time_value(name, &node.settings.value(name));
    let time = time.ok().flatten().unwrap_or_default();
    i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
}
