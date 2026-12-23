//! The change feed (ADR 0074): an index's operations since a cursor of one position per shard, so another system
//! can follow the index. A position is a `_seq_no`; while a first or long read is paged it also carries a horizon,
//! the lowest visible `_seq_no` of the reads since the follower was last caught up, so the shard can tell exactly
//! whether it still keeps every delete the follower needs.

use std::{collections::HashSet, fmt};

use crate::{error::IndexError, shard::Feed, wal::Record};

/// How many changes a read answers when `size` is not given.
pub const DEFAULT_SIZE: usize = 1000;

/// The most changes one read may answer.
pub const MAX_SIZE: usize = 10_000;

/// How many bytes of documents one read answers: a read ends with the document that passes it, whatever its `size`.
pub const MAX_BYTES: usize = 64 << 20;

/// Where a follower is in one shard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    /// The first `_seq_no` the follower has not seen.
    pub seq_no: u64,
    /// The lowest `_seq_no` of a delete the follower may still need, when it is above `seq_no`.
    pub horizon: Option<u64>,
}

impl Position {
    /// The position at `seq_no` with `horizon`, which is kept only when it is above `seq_no`.
    #[must_use]
    pub fn new(seq_no: u64, horizon: u64) -> Self {
        Self {
            seq_no,
            horizon: (horizon > seq_no).then_some(horizon),
        }
    }

    /// The lowest `_seq_no` of a delete the follower needs; `None` at a plain 0, where it holds nothing yet.
    #[must_use]
    pub fn floor(self) -> Option<u64> {
        self.horizon.or((self.seq_no > 0).then_some(self.seq_no))
    }

    /// Whether the follower needs deletes before `oldest`, the oldest one the shard keeps.
    #[must_use]
    pub fn expired(self, oldest: u64) -> bool {
        self.floor().is_some_and(|floor| oldest > floor)
    }

    /// The position after a read up to `visible` that sent changes up to `last` but not all of them.
    #[must_use]
    pub fn after(self, last: u64, visible: u64) -> Self {
        let horizon = self.floor().map_or(visible, |floor| floor.min(visible));
        Self::new(last + 1, horizon)
    }

    fn parse(text: &str) -> Option<Self> {
        let number = |text: &str| {
            (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| text.parse::<u64>().ok())
                .flatten()
        };
        match text.split_once('~') {
            None => Some(Self {
                seq_no: number(text)?,
                horizon: None,
            }),
            Some((seq_no, horizon)) => Some(Self::new(number(seq_no)?, number(horizon)?)),
        }
    }
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.horizon {
            Some(horizon) => write!(f, "{}~{horizon}", self.seq_no),
            None => write!(f, "{}", self.seq_no),
        }
    }
}

/// One position per shard, in shard order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor(pub Vec<Position>);

impl Cursor {
    /// The cursor `text` gives for an index of `shards` shards: a comma list of one position per shard. Without
    /// `text`, every shard starts at 0.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a wrong count or an entry that is not a position.
    pub fn parse(text: Option<&str>, shards: u32) -> Result<Self, IndexError> {
        let Some(text) = text else {
            return Ok(Self(vec![Position::new(0, 0); shards as usize]));
        };
        let positions = text
            .split(',')
            .map(Position::parse)
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| {
                IndexError::illegal_argument(format!(
                    "Failed to parse [since] value [{text}]: expected one _seq_no per shard, such as [12] or [12~40], separated by commas"
                ))
            })?;
        if positions.len() != shards as usize {
            return Err(IndexError::illegal_argument(format!(
                "[since] has {} positions but the index has {shards} shards",
                positions.len()
            )));
        }
        Ok(Self(positions))
    }
}

impl fmt::Display for Cursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (n, position) in self.0.iter().enumerate() {
            if n > 0 {
                f.write_str(",")?;
            }
            write!(f, "{position}")?;
        }
        Ok(())
    }
}

/// What a read found in one shard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardRead {
    /// The first changes from the position, at most the read's `size` and about its share of [`MAX_BYTES`], in `_seq_no`
    /// order.
    pub records: Vec<Record>,
    /// The `_seq_no` of each of `records` that is a change the reader may not see. Such a record holds nothing else.
    pub hidden: HashSet<u64>,
    /// Whether the shard has more visible changes than `records`.
    pub more: bool,
    /// The next `_seq_no` the last refresh made visible.
    pub visible: u64,
}

/// One operation in the feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub shard: u32,
    pub record: Record,
}

/// What a read answers: the changes and the cursor to read from next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub changes: Vec<Change>,
    /// How many changes the reader may not see came between them.
    pub hidden: usize,
    pub next: Cursor,
    /// The next visible `_seq_no` of each shard, summed: how far a reader that caught up would be.
    pub visible: u64,
}

impl Page {
    /// Whether there are changes after this page. Its length does not tell: a page of large documents ends early.
    #[must_use]
    pub fn more(&self) -> bool {
        let next: u64 = self.next.0.iter().map(|position| position.seq_no).sum();
        next < self.visible
    }
}

/// The page of `feeds`, one per shard of `since` in shard order, of index `name`.
///
/// # Errors
///
/// `changes_expired_exception` for a position whose deletes are no longer kept, `illegal_argument_exception` for a
/// position past its shard.
pub fn assemble(
    name: &str,
    since: &Cursor,
    feeds: Vec<Feed>,
    size: usize,
) -> Result<Page, IndexError> {
    let mut reads = Vec::with_capacity(feeds.len());
    for ((number, feed), position) in (0_u32..).zip(feeds).zip(&since.0) {
        match feed {
            Feed::Read(read) => reads.push(read),
            Feed::Expired { oldest } => {
                return Err(IndexError::changes_expired(name, number, oldest));
            }
            Feed::Past { next } => {
                return Err(IndexError::illegal_argument(format!(
                    "[since] position [{position}] is past the next _seq_no [{next}] of shard [{number}] of [{name}]"
                )));
            }
        }
    }
    Ok(page(since, reads, size))
}

/// The first `size` changes of `reads`, one per shard of `since`, in `(_seq_no, shard)` order, and the cursor after
/// them.
#[must_use]
pub fn page(since: &Cursor, reads: Vec<ShardRead>, size: usize) -> Page {
    let mut order: Vec<(u64, u32, usize)> = reads
        .iter()
        .zip(0_u32..)
        .flat_map(|(read, shard)| {
            read.records
                .iter()
                .enumerate()
                .map(move |(n, record)| (record.seq_no, shard, n))
        })
        .collect();
    order.sort_unstable();
    order.truncate(size);
    let mut sent = vec![0_usize; reads.len()];
    for (_, shard, _) in &order {
        sent[*shard as usize] += 1;
    }
    let next = since
        .0
        .iter()
        .zip(&reads)
        .zip(&sent)
        .map(|((position, read), &sent)| {
            if position.seq_no >= read.visible || (sent == 0 && !read.records.is_empty()) {
                *position
            } else if !read.more && sent == read.records.len() {
                Position::new(read.visible, read.visible)
            } else {
                position.after(read.records[sent - 1].seq_no, read.visible)
            }
        })
        .collect();
    let visible = reads.iter().map(|read| read.visible).sum();
    let (mut records, hidden): (Vec<Vec<Option<Record>>>, Vec<HashSet<u64>>) = reads
        .into_iter()
        .map(|read| (read.records.into_iter().map(Some).collect(), read.hidden))
        .unzip();
    let read = order.len();
    let changes: Vec<Change> = order
        .into_iter()
        .filter(|(seq_no, shard, _)| !hidden[*shard as usize].contains(seq_no))
        .filter_map(|(_, shard, n)| {
            records[shard as usize][n]
                .take()
                .map(|record| Change { shard, record })
        })
        .collect();
    Page {
        hidden: read - changes.len(),
        changes,
        next: Cursor(next),
        visible,
    }
}

#[cfg(test)]
mod tests;
