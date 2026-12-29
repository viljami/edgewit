//! Settings that go together: what OpenSearch refuses of their values beside each other (ADR 0444).

use edgewit_cluster::state::balancing;
use edgewit_core::{error::IndexError, units};

use super::lookup::MAX_SHARDS;
use crate::{contexts, error::OpenSearchError, shard_limit};

/// How often an index refreshes that does not say it.
pub(super) const DEFAULT_REFRESH: &str = "cluster.default.index.refresh_interval";
/// The shortest time between refreshes a request may ask for.
pub(super) const SHORTEST_REFRESH: &str = "cluster.minimum.index.refresh_interval";

/// Refuses settings, each read with `value`, that contradict each other.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub(super) fn check(value: impl Fn(&str) -> String) -> Result<(), OpenSearchError> {
    contexts::limits::check_order(&value)?;
    let faults = [refreshes(&value)?, shards(&value), weights(&value)];
    faults.into_iter().flatten().next().map_or(Ok(()), |why| {
        // Each of the two settings refuses the other.
        let error = IndexError::illegal_argument(why);
        Err(error.clone().suppressing(vec![error]).into())
    })
}

fn refreshes(value: impl Fn(&str) -> String) -> Result<Option<String>, OpenSearchError> {
    let read = |name| units::time_value(name, &value(name));
    let Some(default) = read(DEFAULT_REFRESH)? else {
        return Ok(None);
    };
    let shortest = read(SHORTEST_REFRESH)?.unwrap_or_default();
    let shown = contexts::limits::shown;
    Ok((shortest > default).then(|| {
        format!(
            "cluster minimum index refresh interval [{}] more than cluster default index refresh interval [{}]",
            shown(shortest),
            shown(default)
        )
    }))
}

fn shards(value: impl Fn(&str) -> String) -> Option<String> {
    let read = |name| value(name).parse::<i64>().ok();
    let (together, each) = (read(shard_limit::TOGETHER)?, read(MAX_SHARDS)?);
    (together != -1 && together < each).then(|| {
        format!(
            "MaxShardPerCluster {together} should be greater than or equal to MaxShardPerNode {each}"
        )
    })
}

/// The weights of a copy may not both be 0: every node would weigh the same.
fn weights(value: impl Fn(&str) -> String) -> Option<String> {
    let read = |name| value(name).parse::<f64>().ok();
    let sum = read(balancing::SHARD)? + read(balancing::INDEX)?;
    (sum <= 0.0).then(|| {
        format!(
            "Balance factors [{}] and [{}] must sum to a value greater than zero but was [{sum:?}]",
            balancing::INDEX,
            balancing::SHARD
        )
    })
}

#[cfg(test)]
mod tests;
