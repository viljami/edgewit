//! The random numbers of Java's `SplittableRandom`, with which OpenSearch shuffles rows. The same seed gives the same
//! order here and there, and so the same model.

use num_traits::AsPrimitive;

const GOLDEN: u64 = 0x9e37_79b9_7f4a_7c15;

pub struct Splittable {
    state: u64,
    step: u64,
}

const fn mixed(mut bits: u64, first: (u32, u64), second: (u32, u64)) -> u64 {
    bits = (bits ^ (bits >> first.0)).wrapping_mul(first.1);
    (bits ^ (bits >> second.0)).wrapping_mul(second.1)
}

impl Splittable {
    /// What a generator with `seed` gives when it is split for the first time.
    pub const fn split_from(seed: u64) -> Self {
        let mut parent = Self {
            state: seed,
            step: GOLDEN,
        };
        let state = parent.next_state();
        let state = mixed(
            state,
            (30, 0xbf58_476d_1ce4_e5b9),
            (27, 0x94d0_49bb_1331_11eb),
        );
        let step = parent.next_state();
        let step = mixed(
            step,
            (33, 0xff51_afd7_ed55_8ccd),
            (33, 0xc4ce_b9fe_1a85_ec53),
        );
        let step = (step ^ (step >> 33)) | 1;
        let is_plain = (step ^ (step >> 1)).count_ones() < 24;
        Self {
            state: state ^ (state >> 31),
            step: if is_plain {
                step ^ 0xaaaa_aaaa_aaaa_aaaa
            } else {
                step
            },
        }
    }

    const fn next_state(&mut self) -> u64 {
        self.state = self.state.wrapping_add(self.step);
        self.state
    }

    fn bits(&mut self) -> u32 {
        let state = self.next_state();
        let bits = mixed(
            state,
            (33, 0x62a9_d9ed_7997_05f5),
            (28, 0xcb24_d0a5_c88c_35b3),
        );
        (bits >> 32).as_()
    }

    /// A number from 0 up to `bound`, without it.
    pub fn below(&mut self, bound: u32) -> u32 {
        if bound.is_power_of_two() {
            return self.bits() & (bound - 1);
        }
        // The highest numbers would make some results more likely than others.
        let fair = (1_u32 << 31) - (1_u32 << 31) % bound;
        loop {
            let bits = self.bits() >> 1;
            if bits < fair {
                return bits % bound;
            }
        }
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for last in (1..items.len()).rev() {
            let bound = u32::try_from(last + 1).unwrap_or(u32::MAX);
            let other = self.below(bound);
            items.swap(last, other.as_());
        }
    }
}

#[cfg(test)]
mod tests;
