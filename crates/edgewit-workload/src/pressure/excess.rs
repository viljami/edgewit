//! Why a search is stopped: what it used, held against the limits.

use std::{fmt, time::Duration};

use edgewit_core::{
    aggs::values::{count_f64, to_i64},
    units,
};

/// What a search used so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Load {
    pub cpu: Duration,
    pub bytes: u64,
    pub elapsed: Duration,
}

/// What one search may use on a node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub cpu: Duration,
    pub elapsed: Duration,
    /// The bytes from which its memory counts.
    pub bytes: f64,
    /// How many times the average of the last searches its memory must be as well.
    pub variance: f64,
}

/// What a search uses too much of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    Heap,
    Cpu,
    Elapsed,
}

/// What a search used too much of, and how much.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    pub cause: Cause,
    used: String,
    limit: String,
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.cause {
            Cause::Heap => "heap usage",
            Cause::Cpu => "cpu usage",
            Cause::Elapsed => "elapsed time",
        };
        write!(f, "{what} exceeded [{} >= {}]", self.used, self.limit)
    }
}

/// `time` as OpenSearch writes it.
fn shown(time: Duration) -> String {
    units::nanos_text(u64::try_from(time.as_nanos()).unwrap_or(u64::MAX))
}

impl Limits {
    /// Why a search with this `load` is to be stopped on a node that is short of what `short` says, processor and memory.
    /// `average` is the memory of the last searches, once there were enough.
    #[must_use]
    pub fn reasons(&self, load: &Load, short: (bool, bool), average: Option<f64>) -> Vec<Reason> {
        let (cpu, memory) = short;
        let mut reasons = Vec::new();
        let used = count_f64(load.bytes);
        let is_large = |average: f64| used >= self.bytes && used >= average * self.variance;
        if memory && average.is_some_and(is_large) {
            reasons.push(Reason {
                cause: Cause::Heap,
                used: units::bytes_text(load.bytes),
                limit: units::bytes_text(whole(self.bytes)),
            });
        }
        let times = [
            (Cause::Cpu, cpu, load.cpu, self.cpu),
            (Cause::Elapsed, true, load.elapsed, self.elapsed),
        ];
        for (cause, applies, used, limit) in times {
            if applies && used >= limit {
                reasons.push(Reason {
                    cause,
                    used: shown(used),
                    limit: shown(limit),
                });
            }
        }
        reasons
    }
}

/// `bytes` without its fraction.
fn whole(bytes: f64) -> u64 {
    u64::try_from(to_i64(bytes)).unwrap_or(0)
}

#[cfg(test)]
mod tests;
