//! What the change feed reads from one shard (ADR 0074): the documents last written at or after a position and the
//! deletes kept since, as the last refresh left them.

use std::collections::{HashMap, HashSet};

use tantivy::{DocAddress, Searcher};

use crate::{
    changes::{Position, ShardRead},
    error::IndexError,
    store::SchemaFields,
    wal::{Op, Record},
};

use super::Shard;

/// The outcome of a feed read of one shard.
#[derive(Debug)]
pub enum Feed {
    Read(ShardRead),
    /// The position needs deletes before `oldest`, the oldest one the shard keeps.
    Expired {
        oldest: u64,
    },
    /// The position is past `next`, the shard's next `_seq_no`.
    Past {
        next: u64,
    },
}

/// Tells which of some documents the reader of a feed may see.
pub type Shows<'a> =
    &'a dyn Fn(&Searcher, SchemaFields, &[DocAddress]) -> Result<HashSet<DocAddress>, IndexError>;

/// A change before its document is read: a kept delete, or a document's address.
enum Found {
    Delete(Record),
    Doc(DocAddress),
}

impl Shard {
    /// The first `size` changes from `position`, or fewer once their documents have `bytes`, as the last refresh left the
    /// shard. With `shows`, each document it
    /// does not show is a hidden change, and so is each delete: nothing tells whether the reader saw the document.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure, or one of `shows`.
    pub fn feed(
        &self,
        position: Position,
        (size, bytes): (usize, usize),
        shows: Option<Shows<'_>>,
    ) -> Result<Feed, IndexError> {
        let mut inner = self.lock();
        let next = inner.next_seq_no;
        if position.seq_no > next {
            return Ok(Feed::Past { next });
        }
        let oldest = inner.history.oldest();
        if position.expired(oldest) {
            return Ok(Feed::Expired { oldest });
        }
        let visible = if inner.live.is_empty() {
            next
        } else {
            inner.store.committed()
        };
        if position.seq_no >= visible {
            return Ok(Feed::Read(ShardRead {
                records: Vec::new(),
                hidden: HashSet::new(),
                more: false,
                visible,
            }));
        }
        let deletes = inner
            .history
            .deletes_since(position.seq_no.max(oldest))
            .unwrap_or_default();
        // Each document appears once, at its last operation: a page sent twice then has nothing older than the first
        // time.
        let last: HashMap<String, Record> = deletes
            .into_iter()
            .filter(|record| record.seq_no < visible)
            .map(|record| (record.id.clone(), record))
            .collect();
        let mut found = Vec::with_capacity(last.len());
        for (id, record) in last {
            if inner.store.lookup(&id)?.is_none() {
                found.push((record.seq_no, Found::Delete(record)));
            }
        }
        let searcher = inner.store.searcher();
        found.extend(
            inner
                .store
                .written_since(&searcher, position.seq_no)?
                .into_iter()
                .map(|(seq_no, address)| (seq_no, Found::Doc(address))),
        );
        found.sort_unstable_by_key(|(seq_no, _)| *seq_no);
        let mut more = found.len() > size;
        found.truncate(size);
        let hidden = match shows {
            Some(shows) => hidden(&found, shows, &searcher, inner.store.schema_fields())?,
            None => HashSet::new(),
        };
        let mut records = Vec::with_capacity(found.len());
        let (count, mut read) = (found.len(), 0);
        for (seq_no, found) in found {
            records.push(match found {
                _ if hidden.contains(&seq_no) => nothing(seq_no),
                Found::Delete(record) => record,
                Found::Doc(address) => {
                    let (id, doc) = inner.store.doc_at(&searcher, address)?;
                    read += doc.source.len();
                    Record {
                        seq_no: doc.seq_no,
                        op: Op::Index,
                        id,
                        version: doc.version,
                        source: Some(doc.source),
                        routing: doc.routing,
                    }
                }
            });
            if read >= bytes {
                more |= records.len() < count;
                break;
            }
        }
        Ok(Feed::Read(ShardRead {
            records,
            hidden,
            more,
            visible,
        }))
    }
}

/// The `_seq_no` of each of `found` its reader may not see.
fn hidden(
    found: &[(u64, Found)],
    shows: Shows<'_>,
    searcher: &Searcher,
    schema: SchemaFields,
) -> Result<HashSet<u64>, IndexError> {
    let docs: Vec<DocAddress> = found
        .iter()
        .filter_map(|(_, found)| match found {
            Found::Doc(address) => Some(*address),
            Found::Delete(_) => None,
        })
        .collect();
    let visible = shows(searcher, schema, &docs)?;
    Ok(found
        .iter()
        .filter(|(_, found)| !matches!(found, Found::Doc(address) if visible.contains(address)))
        .map(|(seq_no, _)| *seq_no)
        .collect())
}

/// What stands for a hidden change: its place in the feed.
fn nothing(seq_no: u64) -> Record {
    Record {
        seq_no,
        op: Op::Delete,
        id: String::new(),
        version: 0,
        source: None,
        routing: None,
    }
}
