//! The buckets that states hold.

use super::{Agg, Bucket, State};

impl State {
    /// Whether `states`, a shard's, hold one for each of `aggs`. A node of an older release leaves out those it knows
    /// no state for.
    #[must_use]
    pub fn fit(states: &[Self], aggs: &[Agg]) -> bool {
        states.len() == aggs.len()
            && states.iter().zip(aggs).all(|(state, agg)| {
                let mut buckets = state.buckets();
                buckets.all(|bucket| Self::fit(&bucket.subs, &agg.subs))
            })
    }

    /// Its buckets, if it has any.
    #[must_use]
    pub fn buckets(&self) -> Box<dyn Iterator<Item = &Bucket> + '_> {
        match self {
            Self::Buckets(buckets) => Box::new(buckets.iter().map(|(_, bucket)| bucket)),
            Self::Ranges(buckets) => Box::new(buckets.iter()),
            Self::Auto(found) => Box::new(found.buckets.iter().map(|(_, bucket)| bucket)),
            Self::Varied(found) => Box::new(found.all.iter().map(|one| &one.bucket)),
            Self::Significant(found) => Box::new(found.buckets.iter().map(|(_, bucket)| bucket)),
            _ => Box::new(std::iter::empty()),
        }
    }

    /// The same to change.
    pub fn buckets_mut(&mut self) -> Box<dyn Iterator<Item = &mut Bucket> + '_> {
        match self {
            Self::Buckets(buckets) => Box::new(buckets.iter_mut()),
            Self::Ranges(buckets) => Box::new(buckets.iter_mut()),
            Self::Auto(found) => Box::new(found.buckets.iter_mut()),
            Self::Varied(found) => Box::new(found.all.iter_mut().map(|one| &mut one.bucket)),
            Self::Significant(found) => Box::new(found.buckets.iter_mut()),
            _ => Box::new(std::iter::empty()),
        }
    }
}
