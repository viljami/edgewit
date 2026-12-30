//! Random numbers, for `Math.random()` and `Collections.shuffle`. They guard nothing.

use num_traits::AsPrimitive;

use super::Run;

/// A start that differs from run to run.
pub(super) fn seed() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let nanos = since.unwrap_or_default().subsec_nanos();
    (u64::from(nanos) << 32) ^ u64::from(std::process::id()) ^ 0x9e37_79b9_7f4a_7c15
}

impl Run<'_> {
    /// The next number of `SplitMix64`.
    fn next_random(&mut self) -> u64 {
        self.seed = self.seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mixed = (self.seed ^ (self.seed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    /// A number from 0 up to 1.
    pub(crate) fn random(&mut self) -> f64 {
        let bits: f64 = (self.next_random() >> 11).as_();
        bits / 9_007_199_254_740_992.0
    }

    /// A number less than `end`.
    pub(crate) fn random_below(&mut self, end: usize) -> usize {
        let end = u64::try_from(end).unwrap_or(u64::MAX).max(1);
        usize::try_from(self.next_random() % end).unwrap_or(0)
    }
}
