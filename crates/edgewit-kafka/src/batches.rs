//! The record batches of a fetch.
//! <https://kafka.apache.org/documentation/#recordbatch>

use std::collections::HashSet;

use bytes::{Buf, Bytes};
use kafka_protocol::{
    messages::{ProducerId, fetch_response::AbortedTransaction},
    records::{Record as Raw, RecordBatchDecoder},
};

use crate::Error;

/// Where a batch has its length, which counts from after itself.
const LENGTH: usize = 8;
const LENGTH_END: usize = 12;
/// Where a batch has the offset of its last record, counted from its first.
const LAST_OFFSET: usize = 23;
const LAST_OFFSET_END: usize = 27;

/// One message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub offset: i64,
    /// When it was made, or came to the broker, in milliseconds since 1970.
    pub timestamp: i64,
    /// Without one, the message says that its key is deleted.
    pub value: Option<Bytes>,
}

/// The messages of `batches` from `offset` on without those of `aborted` transactions, and the offset after the last batch.
/// The broker may cut off the last batch.
pub fn read(
    mut batches: Bytes,
    offset: i64,
    mut aborted: Vec<AbortedTransaction>,
) -> Result<(Vec<Record>, i64), Error> {
    aborted.sort_by_key(|transaction| transaction.first_offset);
    let mut aborted = aborted.into_iter().peekable();
    // Whose transactions are open, and will be given up.
    let mut open = HashSet::new();
    let mut records = Vec::new();
    let mut next = offset;
    while let Some(length) = number(&batches, LENGTH, LENGTH_END) {
        let end = usize::try_from(length).map_err(Error::failed)? + LENGTH_END;
        if batches.remaining() < end {
            break;
        }
        let mut batch = batches.split_to(end);
        let first = batch.clone().get_i64();
        // A batch keeps its last offset when its last records are removed.
        let last = number(&batch, LAST_OFFSET, LAST_OFFSET_END).unwrap_or_default();
        let last = first + i64::from(last);
        next = next.max(last + 1);
        while let Some(begun) = aborted.next_if(|begun| begun.first_offset <= last) {
            open.insert(begun.producer_id);
        }
        let batch = RecordBatchDecoder::decode(&mut batch).map_err(Error::failed)?;
        // A mark ends the transaction of its producer.
        for record in batch.records.iter().filter(|record| record.control) {
            open.remove(&ProducerId(record.producer_id));
        }
        let is_given_up =
            |record: &Raw| record.transactional && open.contains(&ProducerId(record.producer_id));
        let messages = batch.records.into_iter();
        records.extend(
            messages
                .filter(|record| !record.control && record.offset >= offset)
                .filter(|record| !is_given_up(record))
                .map(|record| Record {
                    offset: record.offset,
                    timestamp: record.timestamp,
                    value: record.value,
                }),
        );
    }
    Ok((records, next))
}

/// The number between two places of a batch, if it is that long.
fn number(batch: &[u8], from: usize, to: usize) -> Option<i32> {
    let bytes = batch.get(from..to)?.try_into().ok()?;
    Some(i32::from_be_bytes(bytes))
}

#[cfg(test)]
mod tests;
