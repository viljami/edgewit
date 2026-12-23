//! What the change feed reads from one shard (ADR 0074): the documents last written at or after a position and the
//! deletes kept since, as the last refresh left them.

use std::{collections::HashMap, io};

use tantivy::DocAddress;

use crate::{
    changes::{Position, ShardRead},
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

/// A change before its document is read: a kept delete, or a document's address.
enum Found {
    Delete(Record),
    Doc(DocAddress),
}

impl Shard {
    /// The first `size` changes from `position`, as the last refresh left the shard.
    ///
    /// # Errors
    ///
    /// Any tantivy or I/O failure.
    pub fn feed(&self, position: Position, size: usize) -> io::Result<Feed> {
        let inner = self.lock();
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
        let more = found.len() > size;
        found.truncate(size);
        let records = found
            .into_iter()
            .map(|(_, found)| match found {
                Found::Delete(record) => Ok(record),
                Found::Doc(address) => {
                    let (id, doc) = inner.store.doc_at(&searcher, address)?;
                    Ok(Record {
                        seq_no: doc.seq_no,
                        op: Op::Index,
                        id,
                        version: doc.version,
                        source: Some(doc.source),
                        routing: doc.routing,
                    })
                }
            })
            .collect::<io::Result<_>>()?;
        Ok(Feed::Read(ShardRead {
            records,
            more,
            visible,
        }))
    }
}
