//! Up to 65,536 numbers whose upper bits are the same, in the way that takes the least room.

use std::ops::RangeInclusive;

/// The lower 16 bits of the numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Container {
    /// Each one, in order.
    Listed(Vec<u16>),
    /// A bit for each number that could be there.
    Bits(Vec<u64>),
    /// The ranges they form, in order.
    Runs(Vec<RangeInclusive<u16>>),
}

impl Container {
    pub fn contains(&self, low: u16) -> bool {
        match self {
            Self::Listed(numbers) => numbers.binary_search(&low).is_ok(),
            Self::Bits(words) => words[usize::from(low / 64)] >> (low % 64) & 1 == 1,
            Self::Runs(runs) => {
                let after = runs.partition_point(|run| *run.start() <= low);
                after > 0 && runs[after - 1].contains(&low)
            }
        }
    }

    pub fn len(&self) -> u64 {
        match self {
            Self::Listed(numbers) => numbers.iter().map(|_| 1).sum(),
            Self::Bits(words) => words.iter().map(|word| u64::from(word.count_ones())).sum(),
            Self::Runs(runs) => runs
                .iter()
                .map(|run| u64::from(run.end() - run.start()) + 1)
                .sum(),
        }
    }

    pub fn iter(&self) -> Box<dyn Iterator<Item = u16> + '_> {
        match self {
            Self::Listed(numbers) => Box::new(numbers.iter().copied()),
            Self::Bits(_) => Box::new((0..=u16::MAX).filter(|low| self.contains(*low))),
            Self::Runs(runs) => Box::new(runs.iter().cloned().flatten()),
        }
    }
}
