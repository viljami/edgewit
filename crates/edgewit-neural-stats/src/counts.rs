//! How often each thing ran on one node.

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

use serde_json::{Map, Value, json};

use crate::{
    names::{EVENTS, MEMORY},
    usage::Usage,
};

const MINUTE: i64 = 60_000;

/// How many full minutes the lately counted are from. One more is kept, for the minute that runs.
const LATELY: i64 = 5;
const KEPT: usize = 6;

/// How often one thing ran, and when.
#[derive(Debug, Clone, Default)]
struct Count {
    all: u64,
    /// The minute it last ran in.
    last: i64,
    /// Some minutes, with how often it ran in each.
    minutes: [(i64, u64); KEPT],
}

impl Count {
    fn add(&mut self, minute: i64) {
        self.all += 1;
        self.last = minute;
        let at = usize::try_from(minute).unwrap_or_default() % KEPT;
        let kept = &mut self.minutes[at];
        if kept.0 != minute {
            *kept = (minute, 0);
        }
        kept.1 += 1;
    }

    /// How often it ran in the full minutes before `minute`.
    fn lately(&self, minute: i64) -> u64 {
        let lately = minute - LATELY..minute;
        let counts = self
            .minutes
            .iter()
            .filter(|(kept, _)| lately.contains(kept));
        counts.map(|(_, count)| count).sum()
    }
}

/// How often each event of [`EVENTS`] happened.
#[derive(Debug, Default)]
pub struct Counts(Mutex<HashMap<&'static str, Count>>);

impl Counts {
    fn held(&self) -> MutexGuard<'_, HashMap<&'static str, Count>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts each of `used`, at `now` in milliseconds.
    pub fn add(&self, used: &[Usage], now: i64) {
        let mut held = self.held();
        for usage in used {
            held.entry(usage.event).or_default().add(now / MINUTE);
        }
    }

    /// Forgets all.
    pub fn clear(&self) {
        self.held().clear();
    }

    /// What this node says of itself at `now`: each event and each memory by its name, with all there is to know.
    #[must_use]
    pub fn told(&self, now: i64) -> Map<String, Value> {
        let held = self.held();
        let none = Count::default();
        let minute = now / MINUTE;
        let events = EVENTS.iter().map(|&name| {
            let count = held.get(name).unwrap_or(&none);
            let told = json!({
                "value": count.all,
                "stat_type": "timestamped_event_counter",
                "trailing_interval_value": count.lately(minute),
                "minutes_since_last_event": minute - count.last,
            });
            (name.to_owned(), told)
        });
        let memory = MEMORY.iter().map(|&name| {
            let told = json!({"value": 0.0, "stat_type": "memory"});
            (name.to_owned(), told)
        });
        events.chain(memory).collect()
    }
}

#[cfg(test)]
mod tests;
