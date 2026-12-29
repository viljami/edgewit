//! Numbers that look random and are the same every time, so that the same rows give the same model.

use num_traits::AsPrimitive;

/// `SplitMix64`.
pub struct Random(u64);

impl Random {
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    const fn bits(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut bits = self.0;
        bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        bits ^ (bits >> 31)
    }

    /// A number from 0 up to 1, without 1.
    pub fn share(&mut self) -> f64 {
        let bits: f64 = (self.bits() >> 11).as_();
        bits / 9_007_199_254_740_992.0
    }
}
