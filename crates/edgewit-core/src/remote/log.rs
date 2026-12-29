//! A shard's write-ahead log in a repository (ADR 0142): the records its last uploaded commit does not hold yet. Each
//! object holds the records of the writes that waited for it together, as one JSON line each.
//!
//! Every key is `<index uuid>/<shard>/translog/<term>/<first _seq_no>-<last _seq_no>`. A primary writes under its own
//! term only, after it uploaded a commit in that term, so a reader needs the log of the newest commit's term alone.

use std::{collections::BTreeMap, io, sync::Arc};

use super::Manifest;
use crate::{snapshot::store::Store, wal::Record};

/// The object that begins a term without records.
const FENCE: &str = "begun";

/// One shard's log in a repository.
#[derive(Debug, Clone)]
pub struct Log {
    store: Arc<dyn Store>,
    base: String,
}

impl Log {
    /// Shard `number` of index `uuid` in `store`.
    #[must_use]
    pub fn new(store: Arc<dyn Store>, uuid: &str, number: u32) -> Self {
        Self {
            store,
            base: format!("{uuid}/{number}/translog"),
        }
    }

    /// Adds `records`, written by the primary of `term`; how many bytes that took.
    ///
    /// # Errors
    ///
    /// The repository cannot be written.
    pub fn append(&self, term: u64, records: &[Record]) -> io::Result<u64> {
        let seq_nos = || records.iter().map(|record| record.seq_no);
        let (Some(first), Some(last)) = (seq_nos().min(), seq_nos().max()) else {
            return Ok(0);
        };
        let mut lines = Vec::new();
        for record in records {
            serde_json::to_writer(&mut lines, record).map_err(io::Error::other)?;
            lines.push(b'\n');
        }
        let key = format!("{}/{term}/{first}-{last}", self.base);
        self.store.write(&key, &lines)?;
        // Only now: a new primary fences before it reads, so it reads the records or this sees its term.
        self.check(term)?;
        Ok(lines.len() as u64)
    }

    /// Ends the terms before `term`: no write of theirs is acknowledged from now on. The primary of `term` does so before
    /// it reads what they left.
    ///
    /// # Errors
    ///
    /// The repository cannot be written, or a later term began.
    pub fn fence(&self, term: u64) -> io::Result<()> {
        self.store
            .write(&format!("{}/{term}/{FENCE}", self.base), b"")?;
        self.check(term)
    }

    /// Refuses `term` once a later one began.
    fn check(&self, term: u64) -> io::Result<()> {
        let terms = self.store.children(&self.base)?;
        match terms
            .iter()
            .filter_map(|later| later.parse::<u64>().ok())
            .max()
        {
            Some(later) if later > term => Err(io::Error::other(format!(
                "primary term [{term}] is over: the log holds records of [{later}]"
            ))),
            _ => Ok(()),
        }
    }

    /// The records after `commit`, oldest first, which its primary acknowledged since, and how many bytes were read.
    ///
    /// # Errors
    ///
    /// The repository cannot be read, or an object is damaged.
    pub fn since(&self, commit: &Manifest) -> io::Result<(Vec<Record>, u64)> {
        let mut records = BTreeMap::new();
        let mut read = 0;
        for (key, last) in self.objects(commit.term)? {
            if last < commit.seq_no {
                continue;
            }
            let bytes = self
                .store
                .read(&key)?
                .ok_or_else(|| io::Error::other(format!("[{key}] is gone")))?;
            read += bytes.len() as u64;
            for line in bytes
                .split(|byte| *byte == b'\n')
                .filter(|line| !line.is_empty())
            {
                let record: Record = serde_json::from_slice(line)
                    .map_err(|err| io::Error::other(format!("[{key}] is damaged: {err}")))?;
                if record.seq_no >= commit.seq_no {
                    records.insert(record.seq_no, record);
                }
            }
        }
        Ok((records.into_values().collect(), read))
    }

    /// Removes what `commit`, the newest one, holds: its term's records before it, and the logs of earlier terms.
    ///
    /// # Errors
    ///
    /// The repository cannot be read or written.
    pub fn trim(&self, commit: &Manifest) -> io::Result<()> {
        for term in self.store.children(&self.base)? {
            if term.parse::<u64>().is_ok_and(|term| term < commit.term) {
                self.store.remove_all(&format!("{}/{term}", self.base))?;
            }
        }
        for (key, last) in self.objects(commit.term)? {
            if last < commit.seq_no {
                self.store.remove(&key)?;
            }
        }
        Ok(())
    }

    /// The objects of primary term `term` as the first and the last `_seq_no` in each, in their order.
    ///
    /// # Errors
    ///
    /// The repository cannot be read.
    pub fn parts(&self, term: u64) -> io::Result<Vec<(u64, u64)>> {
        let objects = self.objects(term)?.into_iter();
        let mut parts: Vec<_> = objects
            .filter_map(|(key, last)| {
                let (first, _) = key.rsplit_once('/')?.1.split_once('-')?;
                Some((first.parse().ok()?, last))
            })
            .collect();
        parts.sort_unstable();
        Ok(parts)
    }

    /// Removes everything of this shard.
    ///
    /// # Errors
    ///
    /// The repository cannot be reached.
    pub fn remove(&self) -> io::Result<()> {
        self.store.remove_all(&self.base)
    }

    /// The key and last `_seq_no` of each object of primary term `term`.
    fn objects(&self, term: u64) -> io::Result<Vec<(String, u64)>> {
        let objects = self.store.list(&format!("{}/{term}", self.base))?;
        let objects = objects.into_iter().filter_map(|object| {
            let (_, last) = object.key.rsplit_once('/')?.1.split_once('-')?;
            let last = last.parse().ok()?;
            Some((object.key, last))
        });
        Ok(objects.collect())
    }
}

#[cfg(test)]
mod tests;
