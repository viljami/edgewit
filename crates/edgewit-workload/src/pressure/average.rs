//! What the last searches used on average.

use std::collections::VecDeque;

use edgewit_core::aggs::values::count_f64;

/// The memory of the last searches, as many as fit in a window.
#[derive(Debug, Default)]
pub struct Average {
    window: usize,
    last: VecDeque<u64>,
    sum: u64,
}

impl Average {
    /// Starts over when the size of the window changes to `window`.
    pub fn resize(&mut self, window: usize) {
        if self.window != window {
            *self = Self {
                window,
                ..Self::default()
            };
        }
    }

    /// Notes what one more search used; the oldest one leaves a full window.
    pub fn note(&mut self, used: u64) {
        if self.is_full() {
            self.sum -= self.last.pop_front().unwrap_or_default();
        }
        // Less than all the memory there is, for each of the searches.
        let used = used.min(u64::MAX - self.sum);
        self.sum += used;
        self.last.push_back(used);
    }

    /// The average of the searches in the window, zero without any.
    #[must_use]
    pub fn value(&self) -> f64 {
        let searches = u64::try_from(self.last.len()).unwrap_or(u64::MAX);
        count_f64(self.sum) / count_f64(searches.max(1))
    }

    /// [`Self::value`] without its fraction.
    #[must_use]
    pub fn whole(&self) -> u64 {
        let searches = u64::try_from(self.last.len()).unwrap_or(u64::MAX);
        self.sum / searches.max(1)
    }

    /// Whether the window holds as many searches as it can: before, the average says too little.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.last.len() >= self.window.max(1)
    }
}

#[cfg(test)]
mod tests;
