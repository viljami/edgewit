//! One vector for a text, of those of its pieces.

use ndarray::{Array1, Array2, Axis};

use crate::{
    config::Pooling,
    network::math::{fraction, normalize},
};

impl Pooling {
    /// What the code of a script does, by the steps in it.
    #[must_use]
    pub fn of_code(code: &str) -> Self {
        if code.contains("torch.max(") {
            Self::Max
        } else if code.contains("torch.sum(") {
            if code.contains("torch.sqrt(") {
                Self::MeanSqrtLen
            } else {
                Self::Mean
            }
        } else {
            Self::Cls
        }
    }

    /// One vector for `vectors`, which has a row for each piece.
    #[must_use]
    pub fn apply(self, vectors: &Array2<f32>) -> Array1<f32> {
        let count = vectors.nrows();
        let sum = || vectors.sum_axis(Axis(0));
        match self {
            Self::Mean => sum() / fraction(count),
            Self::MeanSqrtLen => sum() / fraction(count).sqrt(),
            Self::Max => vectors.map_axis(Axis(0), |column| {
                column.fold(f32::NEG_INFINITY, |most, x| most.max(*x))
            }),
            Self::WeightedMean => {
                let weights = Array1::from_iter((1..=count).map(fraction));
                let sum = weights.sum();
                weights.dot(vectors) / sum
            }
            Self::Cls => vectors.row(0).to_owned(),
            Self::LastToken => vectors.row(count - 1).to_owned(),
        }
    }
}

/// `vector` as long as one.
#[must_use]
pub fn unit(mut vector: Array1<f32>) -> Array1<f32> {
    normalize(vector.view_mut());
    vector
}

#[cfg(test)]
mod tests;
