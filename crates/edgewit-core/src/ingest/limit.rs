//! `cluster.ingest.max_number_processors`: how many processors one pipeline may have (ADR 0444).
//! <https://docs.opensearch.org/3.10/ingest-pipelines/>

use std::sync::atomic::{AtomicUsize, Ordering};

use super::Pipeline;
use crate::error::{ErrorKind, IndexError};

/// The setting.
pub const SETTING: &str = "cluster.ingest.max_number_processors";

/// This node's limit, as `PUT _cluster/settings` last set it.
static MOST: AtomicUsize = AtomicUsize::new(usize::MAX);

/// Sets this node's limit; none for no limit.
pub fn set(most: Option<usize>) {
    MOST.store(most.unwrap_or(usize::MAX), Ordering::Relaxed);
}

/// Refuses a `pipeline` that is stored or tried out when it has more processors than this node allows, those of its
/// `on_failure` lists included.
///
/// # Errors
///
/// OpenSearch's `illegal_state_exception`.
pub fn check(pipeline: &Pipeline) -> Result<(), IndexError> {
    within(pipeline.processors(), MOST.load(Ordering::Relaxed))
}

fn within(processors: usize, most: usize) -> Result<(), IndexError> {
    if processors <= most {
        return Ok(());
    }
    Err(IndexError::of(
        ErrorKind::IllegalStateException,
        format!(
            "Cannot use more than the maximum processors allowed. Number of processors being configured is \
             [{processors}] which exceeds the maximum allowed configuration of [{most}] processors."
        ),
    ))
}

#[cfg(test)]
mod tests;
