//! Writes messages of a stream to their shard, in their order, and says what came of them.

use std::{collections::BTreeMap, time::Duration};

use edgewit_core::{
    bulk::{Operation, stream},
    catalog::IndexMeta,
    engine::Engine,
    error::IndexError,
    ingestion::{self, Fault, Message},
    settings::ingestion::OnError,
    shard::Written,
};

use super::{source::Record, status::Counts};
use crate::{
    error::OpenSearchError,
    ingest::{
        Ingest,
        batch::{Batch, Done},
    },
};

/// How often a message is tried again whose failure may pass, before it is left out.
const RETRIES: u32 = 2;

/// What came of the first messages of a batch.
#[derive(Debug, Default)]
pub(super) struct Taken {
    /// How many are done with: written, or left out.
    pub count: usize,
    pub counts: Counts,
    /// Why the next one is not.
    pub stuck: Option<Stuck>,
}

/// Why a reader does not get past a message.
#[derive(Debug)]
pub(super) enum Stuck {
    /// To try it again may help.
    Retry(IndexError),
    /// It cannot be read, and the index leaves out none.
    Unreadable(IndexError),
}

/// What came of one message.
enum Outcome {
    /// It was not tried.
    Untried,
    Written,
    /// The document is as new.
    Late,
    /// Its pipeline left it out.
    LeftOut,
    Faulty(Fault),
    /// Its pipeline failed.
    InPipeline(IndexError),
    Failed(IndexError),
}

/// Writes `records`, which shard `number` of `meta` reads. The first of them was tried `tries` times before.
pub(super) fn take(
    (engine, ingest): (&Engine, &Ingest),
    (meta, number): (&IndexMeta, u32),
    records: &[Record],
    tries: u32,
) -> Taken {
    let on_error = meta.settings.ingestion.on_error();
    let mut outcomes = BTreeMap::new();
    let mut operations = Vec::with_capacity(records.len());
    let mut places = Vec::with_capacity(records.len());
    for (place, record) in records.iter().enumerate() {
        let message = Message {
            shard: number,
            number: &record.number,
            timestamp: record.timestamp,
            payload: record.value.as_deref(),
        };
        match ingestion::read(meta, &message) {
            Ok(operation) => {
                places.push(place);
                operations.push(operation);
            }
            Err(fault) => {
                let stops = on_error == OnError::Block && !matches!(fault, Fault::Nameless);
                outcomes.insert(place, Outcome::Faulty(fault));
                if stops {
                    break;
                }
            }
        }
    }
    let mut taken = Taken::default();
    let pipelined = Pipelined::run((engine, ingest), meta, operations, on_error);
    taken.counts = pipelined.counts;
    outcomes.extend(
        pipelined
            .ended
            .into_iter()
            .map(|(at, end)| (places[at], end)),
    );
    let (at, operations): (Vec<usize>, Vec<Operation>) = pipelined.write.into_iter().unzip();
    let stops = on_error == OnError::Block;
    match stream::write(engine, meta.clone(), number, operations, stops) {
        Ok(results) => {
            let results = at.into_iter().zip(results);
            outcomes.extend(results.map(|(at, result)| (places[at], outcome(result))));
        }
        Err(error) => outcomes.extend(
            at.into_iter()
                .take(1)
                .map(|at| (places[at], Outcome::Failed(error.clone()))),
        ),
    }
    for place in 0..records.len() {
        let outcome = outcomes.remove(&place).unwrap_or(Outcome::Untried);
        let tries = if place == 0 { tries } else { 0 };
        taken.stuck = taken.counts.of(outcome, on_error, tries);
        if taken.stuck.is_some() {
            break;
        }
        taken.count += 1;
    }
    taken
}

fn outcome(result: Result<Written, IndexError>) -> Outcome {
    match result {
        Ok(_) => Outcome::Written,
        Err(error) if stream::is_late(&error) => Outcome::Late,
        Err(error) => Outcome::Failed(error),
    }
}

/// Whether `error` comes from the node and not from the message.
fn is_of_node(error: &IndexError) -> bool {
    let status = OpenSearchError::from(error.clone()).status();
    status.is_server_error() || [403, 429].contains(&status.as_u16())
}

impl Counts {
    /// Counts the `outcome` of a message that was tried `tries` times before. Returns why the reader cannot go on to the
    /// next one, if it cannot.
    fn of(&mut self, outcome: Outcome, on_error: OnError, tries: u32) -> Option<Stuck> {
        let drops = on_error == OnError::Drop;
        let (error, drops) = match outcome {
            // Only what comes after a failure is not tried.
            Outcome::Untried => return Some(Stuck::Retry(untried())),
            Outcome::Faulty(Fault::Unreadable(error)) => {
                self.unreadable += 1;
                self.unreadable_dropped += u64::from(drops);
                return (!drops).then_some(Stuck::Unreadable(error));
            }
            Outcome::Written => {
                self.processed += 1;
                return None;
            }
            Outcome::Late => {
                self.processed += 1;
                self.conflicts += 1;
                return None;
            }
            Outcome::LeftOut => {
                self.processed += 1;
                self.pipeline_dropped += 1;
                return None;
            }
            Outcome::Faulty(Fault::Nameless) => {
                self.processed += 1;
                self.invalid += 1;
                return None;
            }
            Outcome::Faulty(Fault::Invalid(error)) => {
                self.invalid += 1;
                (error, drops)
            }
            Outcome::Faulty(Fault::Refused(error)) => (error, drops),
            Outcome::InPipeline(error) => {
                self.pipeline_failed += 1;
                (error, drops && tries >= RETRIES)
            }
            Outcome::Failed(error) => {
                let drops = drops && !is_of_node(&error);
                (error, drops)
            }
        };
        self.processed += 1;
        self.failed += 1;
        self.dropped += u64::from(drops);
        (!drops).then_some(Stuck::Retry(error))
    }
}

fn untried() -> IndexError {
    IndexError::illegal_argument("the message was not tried")
}

/// Writes after the index's final pipeline, by their places in the batch.
#[derive(Default)]
struct Pipelined {
    write: Vec<(usize, Operation)>,
    ended: Vec<(usize, Outcome)>,
    counts: Counts,
}

impl Pipelined {
    /// Runs the final pipeline of `meta` on `operations`, if it has one. A stream runs no other.
    fn run(
        (engine, ingest): (&Engine, &Ingest),
        meta: &IndexMeta,
        operations: Vec<Operation>,
        on_error: OnError,
    ) -> Self {
        let ids: Vec<Option<String>> = operations.iter().map(|one| one.id.clone()).collect();
        let runs = operations
            .iter()
            .filter(|one| one.action != edgewit_core::bulk::Action::Delete)
            .count();
        let Batch {
            write,
            done,
            split,
            took,
        } = ingest.operations(engine, operations, Some("_none"));
        let mut pipelined = Self::default();
        if let Some(took) = took {
            pipelined.counts.pipeline_runs = u64::try_from(runs).unwrap_or(u64::MAX);
            pipelined.counts.pipeline_millis = millis(took);
        }
        for ((at, part), operation) in write {
            let is_same = operation.index == meta.name && operation.id == ids[at];
            if !split.contains(&at) && is_same && operation.routing.is_none() {
                pipelined.write.push((at, operation));
            } else if part == 0 {
                pipelined.ended.push((at, Outcome::Failed(moved())));
            }
        }
        for ((at, _), done) in done {
            let outcome = match done {
                Done::Dropped { .. } => Outcome::LeftOut,
                Done::Failed(item) => {
                    Outcome::InPipeline(item.result.err().unwrap_or_else(untried))
                }
            };
            pipelined.ended.push((at, outcome));
        }
        if on_error == OnError::Block {
            pipelined.stop_at_failure();
        }
        pipelined
    }

    /// Leaves nothing to write after the first operation that failed.
    fn stop_at_failure(&mut self) {
        let failures = self.ended.iter();
        let failures = failures.filter(|(_, end)| !matches!(end, Outcome::LeftOut));
        if let Some(first) = failures.map(|(at, _)| *at).min() {
            self.write.retain(|(at, _)| *at < first);
        }
    }
}

/// The error for a document that its pipeline sent elsewhere.
fn moved() -> IndexError {
    IndexError::illegal_argument(
        "the final pipeline of an index that reads a stream may not change [_index], [_id] or [_routing], nor split a \
         document",
    )
}

fn millis(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests;
