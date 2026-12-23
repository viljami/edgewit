//! What each kind of work of one clause or aggregation took, and how often it was done.

use std::{
    array,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use serde_json::{Map, Value, json};

/// A clock for each of `N` kinds of work.
#[derive(Debug)]
pub struct Clocks<const N: usize>([Clock; N]);

#[derive(Debug, Default)]
struct Clock {
    nanos: AtomicU64,
    count: AtomicU64,
}

impl<const N: usize> Default for Clocks<N> {
    fn default() -> Self {
        Self(array::from_fn(|_| Clock::default()))
    }
}

impl<const N: usize> Clocks<N> {
    /// Does `work`, one of the kind `kind`.
    pub fn time<T>(&self, kind: usize, work: impl FnOnce() -> T) -> T {
        let started = Instant::now();
        let done = work();
        self.add(kind, started.elapsed(), 1);
        done
    }

    /// Adds `count` pieces of work of the kind `kind` that took `spent` together.
    pub fn add(&self, kind: usize, spent: Duration, count: u64) {
        let clock = &self.0[kind];
        clock.nanos.fetch_add(nanos(spent), Ordering::Relaxed);
        clock.count.fetch_add(count, Ordering::Relaxed);
    }

    /// The nanoseconds of every kind together.
    #[must_use]
    pub fn total(&self) -> u64 {
        let clocks = self.0.iter();
        clocks
            .map(|clock| clock.nanos.load(Ordering::Relaxed))
            .sum()
    }

    /// `type`, `description`, `time_in_nanos` and `breakdown`, whose kinds are `names`; those in `never` are 0, since
    /// Edgewit does no such work.
    #[must_use]
    pub fn shown(
        &self,
        (kind, description): (&str, &str),
        names: [&str; N],
        never: &[&str],
    ) -> Map<String, Value> {
        let mut breakdown = Map::new();
        for (name, clock) in names.into_iter().zip(&self.0) {
            breakdown.insert(name.to_owned(), clock.nanos.load(Ordering::Relaxed).into());
            let count = clock.count.load(Ordering::Relaxed);
            breakdown.insert(format!("{name}_count"), count.into());
        }
        for name in never {
            breakdown.insert((*name).to_owned(), 0.into());
            breakdown.insert(format!("{name}_count"), 0.into());
        }
        let shown = json!({
            "type": kind,
            "description": description,
            "time_in_nanos": self.total(),
            "breakdown": breakdown,
        });
        match shown {
            Value::Object(shown) => shown,
            _ => Map::new(),
        }
    }
}

/// `spent` in nanoseconds.
#[must_use]
pub fn nanos(spent: Duration) -> u64 {
    u64::try_from(spent.as_nanos()).unwrap_or(u64::MAX)
}
