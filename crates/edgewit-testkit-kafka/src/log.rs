//! The messages of one partition.

use std::time::{SystemTime, UNIX_EPOCH};

use bytes::{Bytes, BytesMut};
use kafka_protocol::records::{
    Compression, NO_PARTITION_LEADER_EPOCH, NO_PRODUCER_EPOCH, NO_PRODUCER_ID, Record,
    RecordBatchEncoder, RecordEncodeOptions, TimestampType,
};

#[derive(Debug)]
struct Batch {
    first: i64,
    /// The offset after its last record.
    next: i64,
    timestamp: i64,
    bytes: Bytes,
}

/// Messages that count together, or not at all.
#[derive(Debug)]
struct Transaction {
    producer: i64,
    first: i64,
    /// The offset after its mark, and whether it counts, once it is over.
    ended: Option<(i64, bool)>,
}

#[derive(Debug, Default)]
pub struct Log {
    batches: Vec<Batch>,
    transactions: Vec<Transaction>,
    next: i64,
}

/// The records of a batch.
struct Given {
    values: Vec<Bytes>,
    compression: Compression,
    producer: Option<i64>,
    /// The key of a mark that is no message.
    mark: Option<Bytes>,
}

impl Log {
    pub fn add(&mut self, messages: &[&str], compression: Compression) {
        let values = messages
            .iter()
            .map(|message| Bytes::copy_from_slice(message.as_bytes()));
        self.batch(Given {
            values: values.collect(),
            compression,
            producer: None,
            mark: None,
        });
    }

    pub fn begin(&mut self, messages: &[&str], producer: i64) {
        self.transactions.push(Transaction {
            producer,
            first: self.next,
            ended: None,
        });
        let values = messages
            .iter()
            .map(|message| Bytes::copy_from_slice(message.as_bytes()));
        self.batch(Given {
            values: values.collect(),
            compression: Compression::None,
            producer: Some(producer),
            mark: None,
        });
    }

    pub fn end(&mut self, producer: i64, is_kept: bool) {
        self.batch(Given {
            values: vec![Bytes::from_static(&[0; 6])],
            compression: Compression::None,
            producer: Some(producer),
            mark: Some(Bytes::copy_from_slice(&[0, 0, 0, is_kept.into()])),
        });
        let next = self.next;
        let mut all = self.transactions.iter_mut();
        let open = all.find(|one| one.producer == producer && one.ended.is_none());
        open.expect("a transaction").ended = Some((next, is_kept));
    }

    pub fn mark(&mut self) {
        self.batch(Given {
            values: vec![Bytes::from_static(&[0; 6])],
            compression: Compression::None,
            producer: None,
            mark: Some(Bytes::from_static(&[0, 0, 0, 1])),
        });
    }

    fn batch(&mut self, given: Given) {
        let Given {
            values,
            compression,
            producer,
            mark,
        } = given;
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let timestamp = i64::try_from(since.expect("a clock").as_millis()).expect("a clock");
        let first = self.next;
        let records: Vec<Record> = (first..)
            .zip(values)
            .map(|(offset, value)| Record {
                transactional: producer.is_some() || mark.is_some(),
                control: mark.is_some(),
                delete_horizon: false,
                partition_leader_epoch: NO_PARTITION_LEADER_EPOCH,
                producer_id: producer.unwrap_or(NO_PRODUCER_ID),
                producer_epoch: NO_PRODUCER_EPOCH,
                timestamp_type: TimestampType::Creation,
                offset,
                // The encoder makes one batch only of those that count on.
                sequence: i32::try_from(offset - first).expect("a few records"),
                timestamp,
                key: mark.clone(),
                value: Some(value),
                headers: kafka_protocol::indexmap::IndexMap::default(),
            })
            .collect();
        let mut bytes = BytesMut::new();
        let options = RecordEncodeOptions {
            version: 2,
            compression,
        };
        RecordBatchEncoder::encode(&mut bytes, &records, &options).expect("a batch");
        self.next += i64::try_from(records.len()).expect("a few records");
        self.batches.push(Batch {
            first,
            next: self.next,
            timestamp,
            bytes: bytes.freeze(),
        });
    }

    pub fn remove_before(&mut self, offset: i64) {
        self.batches.retain(|batch| batch.next > offset);
    }

    /// The offset of the oldest message that is there.
    pub fn first(&self) -> i64 {
        self.batches.first().map_or(self.next, |batch| batch.first)
    }

    /// The offset of the next message to come.
    pub fn next(&self) -> i64 {
        self.next
    }

    /// The offset before which no transaction is open.
    pub fn stable(&self) -> i64 {
        let open = self.transactions.iter().filter(|one| one.ended.is_none());
        open.map(|one| one.first).min().unwrap_or(self.next)
    }

    /// Whose transactions were given up and end after `offset`, and where they begin, the newest first, as the order is not told.
    pub fn given_up(&self, offset: i64) -> impl Iterator<Item = (i64, i64)> {
        let ended = self.transactions.iter().rev();
        ended
            .filter(move |one| matches!(one.ended, Some((next, false)) if next > offset))
            .map(|one| (one.producer, one.first))
    }

    /// The offset of the first batch from `time` on.
    pub fn at(&self, time: i64) -> Option<i64> {
        let mut batches = self.batches.iter();
        Some(batches.find(|batch| batch.timestamp >= time)?.first)
    }

    /// The batches from the one with `offset` on that end at `upto`, up to `most` bytes of them, but at least one.
    pub fn from(&self, offset: i64, upto: i64, most: usize) -> Bytes {
        let mut bytes = Vec::new();
        let batches = self.batches.iter();
        for batch in batches.filter(|batch| batch.next > offset && batch.next <= upto) {
            if !bytes.is_empty() && bytes.len() + batch.bytes.len() > most {
                break;
            }
            bytes.extend_from_slice(&batch.bytes);
        }
        bytes.into()
    }
}
