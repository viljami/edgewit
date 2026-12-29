//! `snapshot.max_concurrent_operations`: how many snapshots are taken at once (ADR 0471).
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/availability-recovery/>

use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
};

use crate::node::Node;

pub(crate) const SETTING: &str = "snapshot.max_concurrent_operations";

/// Refuses to begin with `snapshot` of `repository` while as many snapshots run, in any repository, as may. Finding out
/// reads the repositories, so it is done only once somebody has set a limit.
///
/// # Errors
///
/// OpenSearch's 409 `concurrent_snapshot_execution_exception`.
pub(crate) fn check(
    engine: &Engine,
    node: &Node,
    repository: &str,
    snapshot: &str,
) -> Result<(), IndexError> {
    let Some(most) = node
        .settings
        .get(SETTING)
        .and_then(|most| most.parse().ok())
    else {
        return Ok(());
    };
    let running = running(engine)?;
    if running < most {
        return Ok(());
    }
    Err(IndexError::of(
        ErrorKind::ConcurrentSnapshotExecutionException,
        format!(
            "[{repository}:{snapshot}] Cannot start another operation, already running [{running}] operations and the \
             current limit for concurrent snapshot operations is set to [{most}]"
        ),
    ))
}

/// How many snapshots run. A repository that cannot be read has none that this node knows of.
fn running(engine: &Engine) -> Result<usize, IndexError> {
    let repositories = engine.repositories();
    let mut running = 0;
    for name in repositories.all()?.keys() {
        let infos = repositories
            .get(name)
            .and_then(|(_, location)| repositories.snapshots(&location, name));
        let infos = infos.unwrap_or_default();
        running += infos.iter().filter(|info| info.in_progress).count();
    }
    Ok(running)
}
