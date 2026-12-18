//! Exponential backoff for retries: from 100 ms, doubling up to 30 s, never giving up (ADR 0030). While a sidecar
//! waits, its broker keeps the messages, which is the backpressure towards the producers.

use std::time::Duration;

const FIRST: Duration = Duration::from_millis(100);
const MAX: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff(Duration);

impl Default for Backoff {
    fn default() -> Self {
        Self(FIRST)
    }
}

impl Backoff {
    /// The delay before the next attempt; each call doubles the one after it, up to 30 s.
    pub fn next_delay(&mut self) -> Duration {
        let delay = self.0;
        self.0 = (self.0 * 2).min(MAX);
        delay
    }
}

#[cfg(test)]
mod tests;
