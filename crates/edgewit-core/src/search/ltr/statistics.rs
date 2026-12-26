//! What several numbers are together.

use crate::search::bm25::u32_f32;

/// `number` as a score.
pub fn count(number: usize) -> f32 {
    u32_f32(u32::try_from(number).unwrap_or(u32::MAX))
}

/// How numbers become one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aggregate {
    Mean,
    Max,
    Min,
    Sum,
    /// The standard deviation.
    Deviation,
    /// Nothing: OpenSearch has the name, and answers 0.
    Matches,
}

impl Aggregate {
    /// The one that `term_stat` calls `name`.
    pub fn named(name: &str) -> Option<Self> {
        Some(match name.to_lowercase().as_str() {
            "avg" => Self::Mean,
            "max" => Self::Max,
            "min" => Self::Min,
            "sum" => Self::Sum,
            "stddev" => Self::Deviation,
            "matches" => Self::Matches,
            _ => return None,
        })
    }

    /// What `numbers` are together; 0 for none.
    pub fn of(self, numbers: &[f32]) -> f32 {
        if numbers.is_empty() {
            return 0.0;
        }
        let size = count(numbers.len());
        let mean = || numbers.iter().sum::<f32>() / size;
        match self {
            Self::Mean => mean(),
            // Never below 0, as in OpenSearch.
            Self::Max => numbers.iter().copied().fold(0.0, f32::max),
            Self::Min => numbers.iter().copied().fold(f32::MAX, f32::min),
            Self::Sum => numbers.iter().sum(),
            Self::Deviation => {
                let mean = mean();
                let squares = numbers
                    .iter()
                    .map(|number| (number - mean) * (number - mean));
                (squares.sum::<f32>() / size).sqrt()
            }
            Self::Matches => 0.0,
        }
    }
}
