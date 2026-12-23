//! Making the segments of a snapshot's shard (ADR 0143): its documents are indexed on this node's disk, merged into one
//! segment and uploaded beside the snapshot. The next restore finds them there.

use std::{fs, io, path::Path, sync::Arc};

use tantivy::directory::{Directory, FileHandle};

use crate::{
    mapping::Mappings,
    remote::Commit,
    settings::searchable::Searchable,
    shard::Shard,
    snapshot::{layout, store::Store},
    store::{CommitPoint, sealed},
};

/// How many of a shard's chunks of documents are in memory at once.
const CHUNKS: usize = 16;

/// The last commit of the shard in a directory, its files as they are on disk. A replica's copy lacks the footer that
/// tantivy adds to each file; a directory that is only read needs it.
struct OnDisk<'a> {
    shard: &'a Shard,
    files: Box<dyn Directory>,
}

impl OnDisk<'_> {
    fn open(&self, name: &str) -> io::Result<Arc<dyn FileHandle>> {
        let file = self.files.get_file_handle(Path::new(name));
        file.map_err(io::Error::other)
    }
}

impl Commit for OnDisk<'_> {
    fn point(&self) -> io::Result<CommitPoint> {
        let mut point = self.shard.commit_point()?;
        for (name, size) in &mut point.files {
            *size = self.open(name)?.len() as u64;
        }
        Ok(point)
    }

    fn read(&self, name: &str, offset: u64, len: u64) -> io::Result<Vec<u8>> {
        let file = self.open(name)?;
        let at = |place: u64| usize::try_from(place).map_or(file.len(), |at| at.min(file.len()));
        let bytes = file.read_bytes(at(offset)..at(offset + len))?;
        Ok(bytes.to_vec())
    }
}

/// Makes the segments of shard `number` of the snapshot index `of`, in `store`, unless they are there. `dir`, which is
/// empty, holds them meanwhile, and `memory` bytes the documents being indexed.
///
/// # Errors
///
/// The repository cannot be read or written, or `dir` not written.
pub fn build(
    store: &Arc<dyn Store>,
    of: &Searchable,
    number: u32,
    mappings: &Mappings,
    (dir, memory): (&Path, usize),
) -> io::Result<()> {
    let segments = of.segments(Arc::clone(store), number);
    if segments.latest()?.is_some() {
        return Ok(());
    }
    let shard = Shard::open(dir, memory, mappings)?;
    let mut next_seq_no = 0;
    // A partial snapshot lacks a shard whose node did not answer: it is empty then, as an ordinary restore leaves it.
    if layout::has_shard(store, &of.snapshot, &of.index, number) {
        layout::read_in_parts(
            store,
            (&of.snapshot, &of.index, number),
            CHUNKS,
            |records| {
                let last = records.iter().map(|record| record.seq_no + 1).max();
                next_seq_no = next_seq_no.max(last.unwrap_or(0));
                shard.restore(&records, next_seq_no, 1, None)
            },
        )?;
    }
    shard.force_merge(1)?;
    segments.add_first(&OnDisk {
        shard: &shard,
        files: sealed::open(&dir.join("tantivy"))?,
    })?;
    drop(shard);
    fs::remove_dir_all(dir)
}

#[cfg(test)]
mod tests;
