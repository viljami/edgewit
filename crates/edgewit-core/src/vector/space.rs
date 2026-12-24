//! How near two vectors are, and the score OpenSearch makes of it.
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/knn-spaces/>

use std::array;

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};

use super::DataType;

/// A way to measure how near two vectors are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Space {
    L2,
    Cosine,
    L1,
    Linf,
    InnerProduct,
    Hamming,
}

/// How many numbers are worked on at once: the compiler makes vector instructions of a loop over as many.
const LANES: usize = 16;

impl Space {
    /// In the order OpenSearch lists them.
    pub const ALL: [Self; 6] = [
        Self::L2,
        Self::Cosine,
        Self::L1,
        Self::Linf,
        Self::InnerProduct,
        Self::Hamming,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::L2 => "l2",
            Self::Cosine => "cosinesimil",
            Self::L1 => "l1",
            Self::Linf => "linf",
            Self::InnerProduct => "innerproduct",
            Self::Hamming => "hamming",
        }
    }

    /// Its name in OpenSearch's own code, which some errors show.
    #[must_use]
    pub fn code_name(self) -> &'static str {
        match self {
            Self::L2 => "L2",
            Self::Cosine => "COSINESIMIL",
            Self::L1 => "L1",
            Self::Linf => "LINF",
            Self::InnerProduct => "INNER_PRODUCT",
            Self::Hamming => "HAMMING",
        }
    }

    /// The space that OpenSearch spells `name`, in any case.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        let spelled = |space: &Self| space.name().eq_ignore_ascii_case(name);
        Self::ALL.into_iter().find(spelled)
    }

    /// The one of a field that names none.
    #[must_use]
    pub fn default_of(data_type: DataType) -> Self {
        if data_type == DataType::Binary {
            Self::Hamming
        } else {
            Self::L2
        }
    }

    /// Whether vectors of `data_type` can be measured in it.
    #[must_use]
    pub fn measures(self, data_type: DataType) -> bool {
        (self == Self::Hamming) == (data_type == DataType::Binary)
    }

    /// The distance that [`Self::score`] makes `score` of.
    #[must_use]
    pub fn distance_of(self, score: f32) -> f32 {
        match self {
            Self::Cosine => 2.0 - 2.0 * score,
            Self::InnerProduct if score > 1.0 => 1.0 - score,
            _ => 1.0 / score - 1.0,
        }
    }

    /// The score of a vector at `distance`: higher when nearer, and never below 0.
    #[must_use]
    pub fn score(self, distance: f32) -> f32 {
        match self {
            Self::Cosine => (2.0 - distance) / 2.0,
            Self::InnerProduct if distance < 0.0 => 1.0 - distance,
            _ => 1.0 / (1.0 + distance),
        }
    }
}

/// A vector that others are measured from.
#[derive(Debug, Clone)]
pub struct Probe {
    space: Space,
    vector: Vec<f32>,
    /// The square of its length.
    square: f32,
}

impl Probe {
    #[must_use]
    pub fn new(space: Space, vector: Vec<f32>) -> Self {
        Self {
            space,
            square: square(&vector),
            vector,
        }
    }

    #[must_use]
    pub fn space(&self) -> Space {
        self.space
    }

    /// Its numbers, and the square of its length.
    #[must_use]
    pub fn vector(&self) -> (&[f32], f32) {
        (&self.vector, self.square)
    }

    /// How far `other`, as long as this one, is from it: the square of the distance for `l2`, 1 less the cosine for
    /// `cosinesimil`, the negated product for `innerproduct`, and how many bits differ for `hamming`.
    #[must_use]
    pub fn distance(&self, other: &[f32]) -> f32 {
        let own = self.vector.as_slice();
        match self.space {
            Space::L2 => sum(own, other, |a, b| (a - b) * (a - b)),
            Space::L1 => sum(own, other, |a, b| (a - b).abs()),
            Space::Linf => {
                let pairs = own.iter().zip(other);
                pairs.fold(0.0, |most, (a, b)| most.max((a - b).abs()))
            }
            Space::InnerProduct => -product(own, other),
            Space::Cosine => {
                let lengths = self.square.sqrt() * square(other).sqrt();
                if lengths == 0.0 {
                    // One of them has no direction.
                    return 1.0;
                }
                1.0 - (product(own, other) / lengths).clamp(-1.0, 1.0)
            }
            Space::Hamming => {
                let byte = |number: f32| -> i8 { number.as_() };
                sum(own, other, |a, b| (byte(a) ^ byte(b)).count_ones().as_())
            }
        }
    }
}

/// The square of the length of `vector`.
#[must_use]
pub fn square(vector: &[f32]) -> f32 {
    product(vector, vector)
}

fn product(a: &[f32], b: &[f32]) -> f32 {
    sum(a, b, |a, b| a * b)
}

/// The sum of what `of` makes of each pair.
fn sum(a: &[f32], b: &[f32], of: impl Fn(f32, f32) -> f32) -> f32 {
    let ((a, a_rest), (b, b_rest)) = (a.as_chunks::<LANES>(), b.as_chunks::<LANES>());
    let mut sums = [0.0_f32; LANES];
    for (a, b) in a.iter().zip(b) {
        // Three iterators side by side are not made vector instructions of.
        sums = array::from_fn(|lane| sums[lane] + of(a[lane], b[lane]));
    }
    let rest = a_rest.iter().zip(b_rest);
    let rest: f32 = rest.map(|(a, b)| of(*a, *b)).sum();
    sums.iter().sum::<f32>() + rest
}

#[cfg(test)]
mod tests;
