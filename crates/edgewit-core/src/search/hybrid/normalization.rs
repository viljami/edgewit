//! How the scores of each query of a `hybrid` are made comparable with those of the others: by the least and the most of
//! them, their length, their mean and deviation, or their ranks. All shards count together.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/normalization-processor/>

use super::{combination::narrowed, gathered::Legs};
use crate::error::IndexError;

pub mod bounds;
mod deviation;

use bounds::Bounds;
use deviation::Deviation;

/// The score of a query's last hit, which would be 0.
const LEAST: f32 = 0.001;

/// `rank_constant` without one.
pub const RANK_CONSTANT: u16 = 60;

/// `normalization`.
#[derive(Debug, Clone, PartialEq)]
pub enum Normalization {
    MinMax(Bounds),
    L2,
    ZScore,
    /// `rrf`, with its `rank_constant`.
    Rrf(u16),
}

impl Default for Normalization {
    fn default() -> Self {
        Self::MinMax(Bounds::default())
    }
}

impl Normalization {
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::MinMax(_) => "min_max",
            Self::L2 => "l2",
            Self::ZScore => "z_score",
            Self::Rrf(_) => "rrf",
        }
    }

    /// What an explanation calls it.
    #[must_use]
    pub fn shown(&self) -> String {
        let more = match self {
            Self::MinMax(bounds) => bounds.shown.clone(),
            Self::Rrf(constant) => format!(", rank_constant [{constant}]"),
            Self::L2 | Self::ZScore => String::new(),
        };
        format!("{}{more}", self.name())
    }

    /// Changes the scores of the `queries` that each of `shards` answered.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for more or fewer bounds than queries.
    pub fn run(&self, shards: &mut [Legs], queries: usize) -> Result<(), IndexError> {
        if let Self::MinMax(bounds) = self {
            bounds.check(queries)?;
        }
        for query in 0..queries {
            match self {
                Self::MinMax(bounds) => {
                    let all = scores(shards, query);
                    let least = all.clone().fold(f32::MAX, f32::min);
                    // Java's `Float.MIN_VALUE` is the least above 0.
                    let most = all.fold(f32::from_bits(1), f32::max);
                    let of = bounds.of(query);
                    each(shards, query, |score| of.normalized(score, least, most));
                }
                Self::L2 => {
                    let squares = scores(shards, query).fold(0.0_f32, |sum, one| sum + one * one);
                    let length = narrowed(f64::from(squares).sqrt());
                    each(shards, query, |score| {
                        if length == 0.0 { 0.0 } else { score / length }
                    });
                }
                Self::ZScore => {
                    let found = Deviation::of(scores(shards, query));
                    each(shards, query, |score| found.normalized(score));
                }
                Self::Rrf(constant) => rank(shards, query, *constant),
            }
        }
        Ok(())
    }
}

/// Every score of the query numbered `query`.
fn scores(shards: &[Legs], query: usize) -> impl Iterator<Item = f32> + Clone {
    let legs = shards.iter().filter_map(move |legs| legs.get(query));
    legs.flatten().map(|(_, score)| *score)
}

/// Makes `change` of every score of the query numbered `query`.
fn each(shards: &mut [Legs], query: usize, change: impl Fn(f32) -> f32) {
    let legs = shards.iter_mut().filter_map(|legs| legs.get_mut(query));
    for (_, score) in legs.flatten() {
        *score = change(*score);
    }
}

/// Gives the hits of the query numbered `query` a score by their rank among those of all shards. The hits of a lone
/// shard are ranked as they are sorted.
fn rank(shards: &mut [Legs], query: usize, constant: u16) {
    let alone = shards.len() == 1;
    let legs = shards.iter_mut().enumerate();
    let legs = legs.filter_map(|(shard, legs)| Some((shard, legs.get_mut(query)?)));
    let mut all: Vec<(usize, &mut (u64, f32))> = legs
        .flat_map(|(shard, leg)| leg.iter_mut().map(move |hit| (shard, hit)))
        .collect();
    if !alone {
        all.sort_by(|(a, (first, x)), (b, (second, y))| {
            y.total_cmp(x).then(first.cmp(second)).then(a.cmp(b))
        });
    }
    for (rank, (_, (_, score))) in (1_u64..).zip(all) {
        *score = of_rank(rank, constant);
    }
}

/// 1 / (`constant` + `rank`), to ten digits after the point.
fn of_rank(rank: u64, constant: u16) -> f32 {
    const SCALE: u32 = 10;
    let below = u64::from(constant) + rank;
    let digits = (2 * 10_u64.pow(SCALE) + below) / (2 * below);
    format!("{digits}e-{SCALE}").parse().unwrap_or_default()
}
