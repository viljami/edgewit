//! `requests_per_second`: how long a bulk job waits after a batch, as OpenSearch's
//! `WorkerBulkByScrollTaskState` counts it. A new rate counts at once when it is faster, and from the next batch when
//! it is slower.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/reindex/>

use std::{
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// The longest wait after one batch.
const LONGEST: Duration = Duration::from_secs(60 * 60);

/// Documents a second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rate(f32);

impl Rate {
    pub const UNLIMITED: Self = Self(f32::INFINITY);

    /// `per_second` documents; `None` unless that is more than nothing.
    #[must_use]
    pub fn new(per_second: f32) -> Option<Self> {
        (per_second > 0.0).then_some(Self(per_second))
    }

    /// The rate of each of `parts` that share this one.
    #[must_use]
    pub fn shared_by(self, parts: u16) -> Self {
        Self(self.0 / f32::from(parts.max(1)))
    }

    /// The number, `-1` for no limit, as OpenSearch shows it.
    #[must_use]
    pub fn shown(self) -> f32 {
        if self.0.is_finite() { self.0 } else { -1.0 }
    }

    /// How long `documents` take.
    fn time_for(self, documents: usize) -> Duration {
        // A batch has 10,000 documents at most.
        let documents = f64::from(u16::try_from(documents).unwrap_or(u16::MAX));
        let seconds = documents / f64::from(self.0);
        Duration::try_from_secs_f64(seconds).map_or(LONGEST, |time| time.min(LONGEST))
    }
}

/// What a task's status shows of its waits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Throttle {
    pub rate: Rate,
    /// How long all finished waits took together.
    pub waited: Duration,
    /// What is left of the present one.
    pub left: Duration,
}

/// A wait under way.
#[derive(Debug, Clone, Copy)]
struct Wait {
    planned: Duration,
    end: Instant,
    rate: Rate,
}

#[derive(Debug)]
struct State {
    rate: Rate,
    waited: Duration,
    wait: Option<Wait>,
}

/// The rate of a job, and its wait for the next batch, which another thread may shorten.
#[derive(Debug)]
pub struct Pace {
    state: Mutex<State>,
    changed: Condvar,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                rate: Rate::UNLIMITED,
                waited: Duration::ZERO,
                wait: None,
            }),
            changed: Condvar::new(),
        }
    }
}

impl Pace {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets the rate. A faster one shortens the present wait in proportion.
    pub fn set(&self, rate: Rate) {
        let mut state = self.state();
        state.rate = rate;
        if let Some(wait) = &mut state.wait
            && rate.0 > wait.rate.0
        {
            let now = Instant::now();
            let left = wait.end.saturating_duration_since(now);
            let left = left.mul_f64(f64::from(wait.rate.0) / f64::from(rate.0));
            *wait = Wait {
                planned: left,
                end: now + left,
                rate,
            };
            self.changed.notify_all();
        }
    }

    /// Waits as long as a batch of `documents` should have taken. Blocks the thread.
    pub fn wait_after(&self, documents: usize) {
        let mut state = self.state();
        let planned = state.rate.time_for(documents);
        if planned.is_zero() {
            return;
        }
        state.wait = Some(Wait {
            planned,
            end: Instant::now() + planned,
            rate: state.rate,
        });
        while let Some(wait) = state.wait {
            let left = wait.end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                state.waited += wait.planned;
                state.wait = None;
            } else {
                let waited = self.changed.wait_timeout(state, left);
                state = waited.unwrap_or_else(PoisonError::into_inner).0;
            }
        }
    }

    /// The waits so far.
    #[must_use]
    pub fn throttle(&self) -> Throttle {
        let state = self.state();
        let left = state.wait.map(|wait| wait.end);
        Throttle {
            rate: state.rate,
            waited: state.waited,
            left: left.map_or(Duration::ZERO, |end| {
                end.saturating_duration_since(Instant::now())
            }),
        }
    }
}

#[cfg(test)]
mod tests;
