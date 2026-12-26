//! The box around some points: the least and the most in each dimension.

use crate::numbers::above;

#[derive(Debug, Clone)]
pub struct Bounds {
    pub least: Vec<f32>,
    pub most: Vec<f32>,
}

/// A box that lies elsewhere.
#[derive(Clone, Copy)]
pub struct Sides<'a> {
    pub least: &'a [f32],
    pub most: &'a [f32],
}

impl Bounds {
    pub fn of(point: &[f32]) -> Self {
        Self {
            least: point.to_vec(),
            most: point.to_vec(),
        }
    }

    pub fn sides(&self) -> Sides<'_> {
        Sides {
            least: &self.least,
            most: &self.most,
        }
    }

    pub fn add(&mut self, other: Sides) {
        for (least, other) in self.least.iter_mut().zip(other.least) {
            *least = least.min(*other);
        }
        for (most, other) in self.most.iter_mut().zip(other.most) {
            *most = most.max(*other);
        }
    }
}

impl<'a> Sides<'a> {
    pub fn point(point: &'a [f32]) -> Self {
        Self {
            least: point,
            most: point,
        }
    }

    pub fn owned(self) -> Bounds {
        Bounds {
            least: self.least.to_vec(),
            most: self.most.to_vec(),
        }
    }

    /// The least and the most in each dimension.
    pub fn each(self) -> impl DoubleEndedIterator<Item = (f32, f32)> + ExactSizeIterator + 'a {
        self.least.iter().copied().zip(self.most.iter().copied())
    }

    /// The sum of the sides.
    pub fn size(self) -> f64 {
        self.each()
            .map(|(least, most)| f64::from(most - least))
            .sum()
    }

    pub fn contains(self, point: &[f32]) -> bool {
        let mut sides = self.each().zip(point);
        sides.all(|((least, most), at)| least <= *at && *at <= most)
    }

    /// Whether `point` is inside and touches no side.
    pub fn is_around(self, point: &[f32]) -> bool {
        let mut sides = self.each().zip(point);
        sides.all(|((least, most), at)| least < *at && *at < most)
    }

    /// How likely a random cut through this box and `point` parts the two.
    pub fn parted(self, point: &[f32]) -> f64 {
        let below = self
            .least
            .iter()
            .zip(point)
            .map(|(side, at)| above(*side, *at));
        let over = self
            .most
            .iter()
            .zip(point)
            .map(|(side, at)| above(*at, *side));
        let outside = over.sum::<f64>() + below.sum::<f64>();
        if outside == 0.0 {
            return 0.0;
        }
        outside / (self.size() + outside)
    }
}
