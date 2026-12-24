//! A number of a column.

use std::cmp::Ordering;

use num_traits::AsPrimitive;
use serde_json::Number;

/// A number as a column holds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Num {
    Int(i64),
    /// A whole number past the end of an `i64`; every other is an [`Int`](Self::Int).
    Big(u64),
    Float(f64),
}

impl Num {
    /// The number read as a long, as Java casts it.
    #[must_use]
    pub fn as_i64(self) -> i64 {
        match self {
            Self::Int(n) => n,
            Self::Big(_) => i64::MAX,
            Self::Float(n) => n.as_(),
        }
    }

    #[must_use]
    pub fn of(number: u64) -> Self {
        i64::try_from(number).map_or(Self::Big(number), Self::Int)
    }

    #[must_use]
    pub fn of_json(number: &Number) -> Self {
        let whole = number.as_i64().map(Self::Int);
        whole
            .or_else(|| number.as_u64().map(Self::Big))
            .unwrap_or_else(|| Self::Float(number.as_f64().unwrap_or(0.0)))
    }

    /// Compares exactly when both are whole numbers, else as `f64`.
    #[must_use]
    pub fn compare(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a.cmp(&b),
            (Self::Big(a), Self::Big(b)) => a.cmp(&b),
            (Self::Int(_), Self::Big(_)) => Ordering::Less,
            (Self::Big(_), Self::Int(_)) => Ordering::Greater,
            (a, b) => a.as_f64().total_cmp(&b.as_f64()),
        }
    }

    /// The value as `f64`: an integer rounds to the nearest `f64`, ties to even.
    #[must_use]
    pub fn as_f64(self) -> f64 {
        match self {
            Self::Int(n) => n.as_(),
            Self::Big(n) => n.as_(),
            Self::Float(n) => n,
        }
    }
}
