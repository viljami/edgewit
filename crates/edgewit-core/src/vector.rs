//! Vectors to search by nearness (ADR 0187): what a `knn_vector` field holds, how its column keeps it, and how near two
//! vectors are.

use serde::{Deserialize, Serialize};

pub mod packed;
pub mod read;
pub mod sketch;
pub mod space;

pub use space::Space;

/// What the numbers of a vector are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataType {
    #[default]
    Float,
    HalfFloat,
    /// Whole numbers from -128 to 127.
    Byte,
    /// Bits, eight of them given as one number from -128 to 127.
    Binary,
}

impl DataType {
    pub const NAMES: [(&'static str, Self); 4] = [
        ("binary", Self::Binary),
        ("byte", Self::Byte),
        ("float", Self::Float),
        ("half_float", Self::HalfFloat),
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Float => "float",
            Self::HalfFloat => "half_float",
            Self::Byte => "byte",
            Self::Binary => "binary",
        }
    }

    /// Whether a vector is of whole numbers from -128 to 127.
    #[must_use]
    pub fn is_whole(self) -> bool {
        matches!(self, Self::Byte | Self::Binary)
    }

    /// How many numbers a vector of `dimension` dimensions is given as.
    #[must_use]
    pub fn length(self, dimension: usize) -> usize {
        match self {
            Self::Binary => dimension / 8,
            _ => dimension,
        }
    }
}
