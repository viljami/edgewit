//! Who takes a running snapshot (ADR 0171). A node that is killed while it takes one cannot mark it as ended, and the mark
//! would stay for good: such a snapshot can be neither restored nor counted, and a snapshot policy waits for it. So a
//! snapshot names the process that takes it, and once that process is gone it counts as ended, `PARTIAL` when a shard is
//! missing.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{
    Repositories,
    layout::{self, Info},
    store::Store,
};

/// One run of one node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Taker {
    pub cluster_uuid: String,
    pub node: String,
    /// When its process started, in epoch milliseconds.
    pub started: u64,
}

/// What a node knows of the processes that take snapshots.
pub trait Takers: Send + Sync + std::fmt::Debug {
    /// This one.
    fn this(&self) -> Taker;

    /// Whether `taker` has ended for certain. One of another cluster, which may use the same repository, has not.
    fn is_gone(&self, taker: &Taker) -> bool;
}

impl Repositories {
    /// Asks `takers` who takes snapshots. Only the first call counts.
    pub fn set_takers(&self, takers: Arc<dyn Takers>) {
        let _ = self.takers.set(takers);
    }

    /// This process, as the taker of a new snapshot.
    #[must_use]
    pub fn taker(&self) -> Option<Taker> {
        self.takers.get().map(|takers| takers.this())
    }

    /// `info` as it is: ended when it says that it is running, but its taker is gone.
    #[must_use]
    pub fn settled(&self, location: &dyn Store, mut info: Info) -> Info {
        let gone = |taker| {
            self.takers
                .get()
                .is_some_and(|takers| takers.is_gone(taker))
        };
        if info.in_progress && info.taker.as_ref().is_some_and(gone) {
            layout::end(location, &mut info);
        }
        info
    }

    /// The snapshot `snapshot` of `repository`, [settled](Self::settled).
    ///
    /// # Errors
    ///
    /// Those of [`layout::read_info`].
    pub fn snapshot(
        &self,
        location: &dyn Store,
        repository: &str,
        snapshot: &str,
    ) -> Result<Info, crate::error::IndexError> {
        layout::read_info(location, repository, snapshot).map(|info| self.settled(location, info))
    }

    /// Every snapshot of `repository` by start time, [settled](Self::settled).
    ///
    /// # Errors
    ///
    /// Those of [`layout::list`].
    pub fn snapshots(
        &self,
        location: &dyn Store,
        repository: &str,
    ) -> Result<Vec<Info>, crate::error::IndexError> {
        let infos = layout::list(location, repository)?;
        Ok(infos
            .into_iter()
            .map(|info| self.settled(location, info))
            .collect())
    }

    /// Writes down the end of the snapshots in `repository` that an earlier run of this node left running, so the
    /// other nodes see it too.
    ///
    /// # Errors
    ///
    /// The repository cannot be opened, read or written.
    pub fn end_own(&self, repository: &str) -> Result<(), crate::error::IndexError> {
        let Some(this) = self.taker() else {
            return Ok(());
        };
        if self.is_read_only(repository)? {
            return Ok(());
        }
        let (_, location) = self.get(repository)?;
        for info in layout::list(&location, repository)? {
            let own = info
                .taker
                .as_ref()
                .is_some_and(|taker| taker.node == this.node);
            if own && info.in_progress {
                let settled = self.settled(&location, info);
                if !settled.in_progress {
                    layout::write_info(&location, &settled)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
