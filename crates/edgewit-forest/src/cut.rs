//! Random cuts through the box of some points.

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};

use crate::{bounds::Sides, random::Random};

/// Points with at most `value` in `dimension` are on the left.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Cut {
    pub dimension: u16,
    pub value: f32,
}

impl Cut {
    /// The cut at `part` of the way along the sides of the box around `sides` and `point`, which are not the same.
    pub fn new(part: f64, point: &[f32], sides: Sides) -> Self {
        let around = || {
            let sides = sides.each().zip(point);
            sides.map(|((least, most), at)| (least.min(*at), most.max(*at)))
        };
        let length: f64 = around().map(|(least, most)| f64::from(most - least)).sum();
        let mut remains = part * length;
        for (dimension, (least, most)) in around().enumerate() {
            let side = f64::from(most - least);
            if remains <= side && side > 0.0 {
                let value: f32 = (f64::from(least) + remains).as_();
                let value = if value >= most {
                    most.next_down()
                } else {
                    value
                };
                return Self {
                    dimension: dimension.as_(),
                    value,
                };
            }
            remains -= side;
        }
        // Rounding went past the last side.
        let highest: f64 = i64::MAX.as_();
        let first = Random::new((part * highest / 2.0).as_()).double() < 0.5;
        let mut wide = around()
            .enumerate()
            .filter(|(_, (least, most))| most > least);
        let chosen = if first { wide.next() } else { wide.next_back() };
        chosen.map_or(
            Self {
                dimension: 0,
                value: 0.0,
            },
            |(dimension, (_, most))| Self {
                dimension: dimension.as_(),
                value: most.next_down(),
            },
        )
    }

    pub fn is_left(self, point: &[f32]) -> bool {
        point[usize::from(self.dimension)] <= self.value
    }

    /// Whether `point` is on one side and the box on the other.
    pub fn parts(self, point: &[f32], sides: Sides) -> bool {
        if self.is_left(point) {
            self.value < sides.least[usize::from(self.dimension)]
        } else {
            self.value >= sides.most[usize::from(self.dimension)]
        }
    }
}
