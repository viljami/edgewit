//! Search backpressure (ADR 0449): which searches a node with too much to do stops, and how many of them it may stop.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/search-backpressure/>

mod average;
mod bucket;
mod excess;

pub use average::Average;
pub use bucket::Bucket;
pub use excess::{Cause, Limits, Load, Reason};

/// A resource of the node that was short at one look after another.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Streak(u32);

impl Streak {
    /// Notes whether the resource is short now: whether it was at the last `needed` looks.
    pub fn note(&mut self, is_short: bool, needed: u32) -> bool {
        self.0 = if is_short {
            self.0.saturating_add(1)
        } else {
            0
        };
        self.0 >= needed
    }
}

#[cfg(test)]
mod tests;
