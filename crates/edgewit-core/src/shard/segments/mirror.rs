//! A copy that only searches (ADR 0144): it takes the shard's commits from the repository its primary uploads them to,
//! and holds no writes.

use std::{io, time::Instant};

use super::Shard;
use crate::remote::{Manifest, Seen, Segments, is_deletes};

impl Shard {
    /// Makes the newest commit in `segments` this copy's, copying the files it lacks. `seen` is the commit it already
    /// has from there, when known. Returns the commit it has now: `None` when the repository has none.
    ///
    /// # Errors
    ///
    /// The repository cannot be read, or a file not written; the copy keeps the commit it had.
    pub fn mirror(&self, segments: &Segments, seen: Option<Seen>) -> io::Result<Option<Seen>> {
        let Some(newest) = segments.latest()? else {
            return Ok(None);
        };
        let now = (newest.term, newest.seq_no);
        let held = self.lock_kept()?.store.committed();
        if seen == Some(now) && held == newest.seq_no {
            return Ok(seen);
        }
        for name in self.to_copy(&newest, seen.map(|(term, _)| term))? {
            let Some(file) = newest.files.iter().find(|file| file.name == name) else {
                continue;
            };
            let mut part = 0..;
            self.copy_segment_file(&name, || match part.next() {
                Some(part) => segments.read(file, part),
                None => Ok(None),
            })?;
        }
        let mut inner = self.lock_kept()?;
        let point = newest.point();
        inner.store.install(&point)?;
        inner.next_seq_no = point.seq_no;
        inner.last_refresh = Instant::now();
        Ok(Some(now))
    }

    /// The files of `newest` to copy when this copy's last commit from the repository is of `term`.
    fn to_copy(&self, newest: &Manifest, term: Option<u64>) -> io::Result<Vec<String>> {
        let point = newest.point();
        let mut names = self.lock_kept()?.store.missing_files(&point);
        if term != Some(newest.term) {
            let deletes = point.files.iter().map(|(name, _)| name);
            for name in deletes.filter(|name| is_deletes(name)) {
                if !names.contains(name) {
                    names.push(name.clone());
                }
            }
        }
        Ok(names)
    }
}

#[cfg(test)]
mod tests;
