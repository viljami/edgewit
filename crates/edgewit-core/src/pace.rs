//! Keeping to so many bytes in a second, over everything that shares a [`Pace`].

use std::{
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

/// When what was let through so far has had its time.
#[derive(Debug, Default)]
pub struct Pace(Mutex<Option<Instant>>);

impl Pace {
    /// Waits until `bytes` more may go at `rate` bytes a second; 0 is no limit.
    pub fn wait(&self, bytes: usize, rate: u64) {
        std::thread::sleep(self.next(Instant::now(), time_of(bytes, rate)));
    }

    /// How long from `now` on to wait before letting through what takes `time`.
    fn next(&self, now: Instant, time: Duration) -> Duration {
        let mut free = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let start = free.map_or(now, |free| free.max(now));
        *free = Some(start + time);
        start - now
    }
}

/// How long `bytes` take at `rate` bytes a second.
fn time_of(bytes: usize, rate: u64) -> Duration {
    let nanos = (bytes as u128 * 1_000_000_000).checked_div(rate.into());
    Duration::from_nanos(u64::try_from(nanos.unwrap_or(0)).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests;
