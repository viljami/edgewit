//! Search backpressure (ADR 0449): while searches run, [`watch`] looks at the node every second. When the node is short of
//! processors or memory for several looks in a row, it names the searches that used too much, or stops them. The rules are in
//! `edgewit-workload`; here are the whole searches that run ([`whole`]), the look ([`look`]) and the numbers ([`stats`]).

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use edgewit_workload::pressure::{Average, Bucket, Cause, Reason, Streak};

use super::state::lock;
use crate::{node::Node, nodes_stats::system};

mod look;
pub mod settings;
mod stats;
mod whole;

pub(crate) use stats::stats;
pub(super) use whole::Halt;
pub(crate) use whole::Whole;

use settings::{Mode, Names};

/// The time between two looks.
const INTERVAL: Duration = Duration::from_secs(1);

/// What a node knows of search backpressure.
#[derive(Debug, Default)]
pub(super) struct Pressure {
    running: HashMap<u64, Arc<whole::Task>>,
    is_watched: bool,
    /// How long the node has been short of processors and of memory.
    streaks: (Streak, Streak),
    /// The processor time of this process at the last look.
    ticks: Option<(Instant, u64)>,
    whole: Side,
    parts: Side,
}

/// What a node counted of the whole searches, or of the parts of searches, since it started.
#[derive(Debug, Default)]
struct Side {
    completed: u64,
    cancelled: u64,
    /// How many looks ended because no more could be stopped.
    limited: u64,
    /// How many were stopped because of what.
    heap: u64,
    cpu: u64,
    elapsed: u64,
    average: Average,
    by_time: Bucket,
    by_done: Bucket,
}

impl Side {
    fn note(&mut self, reasons: &[Reason]) {
        self.cancelled += 1;
        for reason in reasons {
            *match reason.cause {
                Cause::Heap => &mut self.heap,
                Cause::Cpu => &mut self.cpu,
                Cause::Elapsed => &mut self.elapsed,
            } += 1;
        }
    }
}

impl Pressure {
    /// The whole searches or the parts, and the names of their settings.
    fn side(&mut self, is_whole: bool) -> (&mut Side, &'static Names) {
        if is_whole {
            (&mut self.whole, &settings::WHOLE)
        } else {
            (&mut self.parts, &settings::PART)
        }
    }
}

/// Counts a whole search, or a part of one, that used `bytes` as done, unless it `is_stopped`.
pub(super) fn done(node: &Node, is_whole: bool, bytes: u64, is_stopped: bool) {
    if Mode::of(&node.settings) == Mode::Disabled {
        return;
    }
    let mut pressure = lock(&node.workload.pressure);
    let (side, names) = pressure.side(is_whole);
    side.completed += u64::from(!is_stopped);
    side.average.resize(names.window(&node.settings));
    // What a search inside of another one used counts with that one.
    if bytes > 0 {
        side.average.note(bytes);
    }
}

/// Looks at `node` every second until no search runs, unless something does already.
pub(super) fn watch(node: &Arc<Node>) {
    let mut pressure = lock(&node.workload.pressure);
    if std::mem::replace(&mut pressure.is_watched, true) {
        return;
    }
    pressure.ticks = system::own_ticks().map(|ticks| (Instant::now(), ticks));
    drop(pressure);
    let node = Arc::clone(node);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(INTERVAL).await;
            if !look::look(&node) {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests;
