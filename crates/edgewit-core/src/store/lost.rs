//! Writes that went away with their writer. A commit that fails, as on a full disk, takes the writer and every write
//! since the last commit with it, and so does an indexing thread that dies. The shard still has those writes, in its
//! WAL and its live map, and must index them again before the next commit.

use super::Store;

impl Store {
    /// Whether writes since the last commit are gone. Until a commit succeeds, one that covers them must first be given
    /// them again.
    #[must_use]
    pub fn lost_writes(&self) -> bool {
        self.lost
    }

    /// Drops a writer that takes no more writes, so the next write opens a new one. What it held is lost.
    pub(crate) fn lose_writer(&mut self) {
        self.abandon();
        self.lost = true;
    }
}
