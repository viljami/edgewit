//! `java.util.Random`, so that a forest with a seed grows as it does in Java.

use num_traits::AsPrimitive;

const MULTIPLIER: i64 = 0x5_DEEC_E66D;
const MASK: i64 = (1 << 48) - 1;

pub struct Random(i64);

impl Random {
    #[must_use]
    pub fn new(seed: i64) -> Self {
        Self((seed ^ MULTIPLIER) & MASK)
    }

    fn next(&mut self, bits: u32) -> i64 {
        self.0 = self.0.wrapping_mul(MULTIPLIER).wrapping_add(0xB) & MASK;
        let whole: i32 = (self.0 >> (48 - bits)).as_();
        whole.into()
    }

    pub fn long(&mut self) -> i64 {
        let high = self.next(32) << 32;
        high.wrapping_add(self.next(32))
    }

    /// From 0 to 1, without 1.
    pub fn double(&mut self) -> f64 {
        let whole: f64 = ((self.next(26) << 27) + self.next(27)).as_();
        let all: f64 = (1_i64 << 53).as_();
        whole / all
    }
}

/// A generator that only its next seed is kept of: each number comes from a [`Random`] of its own.
pub fn replayed(seed: &mut i64) -> f64 {
    let mut random = Random::new(*seed);
    *seed = random.long();
    random.double()
}
