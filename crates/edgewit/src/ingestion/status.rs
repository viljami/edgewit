//! What a reader tells of itself, and what it is told.

use std::sync::{Mutex, MutexGuard, PoisonError};

use edgewit_core::{
    ingestion::{Next, Position},
    settings::ingestion::OnError,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;

/// What a reader does, as `_state` names it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Poller {
    /// It has not found its partition yet.
    #[default]
    None,
    Polling,
    Processing,
    Paused,
}

impl Poller {
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::Polling => "POLLING",
            Self::Processing => "PROCESSING",
            Self::Paused => "PAUSED",
        }
    }
}

/// What a reader counts. A message that is tried again counts again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Counts {
    pub processed: u64,
    /// Those of the processed that do not say what to write.
    pub invalid: u64,
    pub conflicts: u64,
    pub failed: u64,
    pub dropped: u64,
    pub polled: u64,
    pub consumer_errors: u64,
    /// The messages that cannot be read.
    pub unreadable: u64,
    pub unreadable_dropped: u64,
    pub pipeline_runs: u64,
    pub pipeline_millis: u64,
    pub pipeline_failed: u64,
    pub pipeline_dropped: u64,
}

impl Counts {
    pub(super) fn add(&mut self, more: &Self) {
        self.processed += more.processed;
        self.invalid += more.invalid;
        self.conflicts += more.conflicts;
        self.failed += more.failed;
        self.dropped += more.dropped;
        self.polled += more.polled;
        self.consumer_errors += more.consumer_errors;
        self.unreadable += more.unreadable;
        self.unreadable_dropped += more.unreadable_dropped;
        self.pipeline_runs += more.pipeline_runs;
        self.pipeline_millis += more.pipeline_millis;
        self.pipeline_failed += more.pipeline_failed;
        self.pipeline_dropped += more.pipeline_dropped;
    }
}

/// Where a partition ends for now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    /// Before the message with this offset, which is to come.
    Offset(i64),
    /// Kinesis does not say how many messages there are.
    Unknown { is_behind: bool },
}

#[derive(Debug, Default)]
pub(super) struct Inner {
    pub poller: Poller,
    /// Where the reader is, once it has found its partition.
    pub position: Option<Position>,
    /// It stopped by itself, until it is told to go on.
    pub is_stuck: bool,
    pub counts: Counts,
    pub end: Option<End>,
    /// When the last message was sent that it took, in milliseconds since 1970.
    pub taken: i64,
}

/// What the other nodes are told of a reader.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Seen {
    pub poller: Poller,
    pub position: Option<Position>,
    pub is_stuck: bool,
}

impl Inner {
    /// How many messages the reader is behind; -1 while that is not known, and 0 for a stream that does not say.
    fn behind(&self) -> i64 {
        let next = self.position.as_ref().map(|position| &position.next);
        match (self.end, next) {
            (Some(End::Offset(end)), Some(Next::Offset(next))) => (end - next).max(0),
            (Some(End::Unknown { .. }), _) => 0,
            _ => -1,
        }
    }

    fn is_behind(&self) -> bool {
        match self.end {
            Some(End::Unknown { is_behind }) => is_behind,
            _ => self.behind() > 0,
        }
    }
}

/// The state of one reader, which its index's APIs share with it.
#[derive(Debug, Default)]
pub(super) struct Status {
    inner: Mutex<Inner>,
    /// Told when the reader is to look again at what it is told.
    pub wake: Notify,
}

impl Status {
    pub(super) fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the reader is at.
    pub(super) fn seen(&self) -> Seen {
        let inner = self.lock();
        Seen {
            poller: inner.poller,
            position: inner.position.clone(),
            is_stuck: inner.is_stuck,
        }
    }

    /// Sets what the reader does now.
    pub(super) fn is(&self, poller: Poller) {
        self.lock().poller = poller;
    }

    pub(super) fn count(&self, more: &Counts) {
        self.lock().counts.add(more);
    }

    /// The `polling_ingest_stats` of a shard, at the time `now`.
    pub(super) fn stats(&self, now: i64) -> Value {
        let inner = self.lock();
        let counts = &inner.counts;
        let behind = inner.behind();
        let is_late = inner.is_behind() && inner.poller != Poller::Paused && inner.taken > 0;
        json!({
            "message_processor_stats": {
                "total_processed_count": counts.processed,
                "total_invalid_message_count": counts.invalid,
                "total_version_conflicts_count": counts.conflicts,
                "total_failed_count": counts.failed,
                "total_failures_dropped_count": counts.dropped,
                "total_processor_thread_interrupt_count": 0,
            },
            "consumer_stats": {
                "total_polled_count": counts.polled,
                "total_consumer_error_count": counts.consumer_errors,
                "total_poller_message_failure_count": counts.unreadable,
                "total_poller_message_dropped_count": counts.unreadable_dropped,
                "total_duplicate_message_skipped_count": 0,
                "lag_in_millis": if is_late { (now - inner.taken).max(0) } else { 0 },
                "pointer_based_lag": behind,
            },
            "pipeline_stats": {
                "total_execution_count": counts.pipeline_runs,
                "total_execution_time_in_millis": counts.pipeline_millis,
                "total_failed_count": counts.pipeline_failed,
                "total_dropped_count": counts.pipeline_dropped,
            },
        })
    }
}

/// What the index says of its readers.
#[derive(Debug, Clone, Copy)]
pub(super) struct Told {
    pub is_paused: bool,
    pub is_blocked: bool,
    pub on_error: OnError,
}

/// The entry of a shard in `_state`: what its reader is at, if it has one yet, on the node named `node`.
pub(super) fn shard(number: u32, seen: Option<Seen>, told: Told, node: &str) -> Value {
    let Seen {
        poller,
        position,
        is_stuck,
    } = seen.unwrap_or_default();
    let pointer = position.map_or_else(String::new, |position| {
        let last = position.last;
        match position.next {
            Next::Offset(_) => format!("KafkaOffset{{offset={last}}}"),
            _ => format!("SequenceNumber{{sequenceNumber={last}}}"),
        }
    });
    json!({
        "shard": number,
        "poller_state": poller.as_str(),
        "error_policy": told.on_error.as_str(),
        "poller_paused": told.is_paused || is_stuck,
        "write_block_enabled": told.is_blocked,
        "batch_start_pointer": pointer,
        "is_primary": true,
        "node": node,
    })
}

#[cfg(test)]
mod tests;
