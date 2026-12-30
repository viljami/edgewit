//! How much a filter can make of a text at most, so that few texts need to be analyzed to know that they fit a
//! [`Budget`](crate::analysis::budget::Budget).

use super::Filter;
use crate::java_regex::JavaRegex;

/// The tokens of a text, or what they can grow to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    /// How many tokens.
    pub count: usize,
    /// All their bytes.
    pub bytes: usize,
    /// The bytes of the longest.
    pub longest: usize,
}

impl Size {
    /// `tokens` times as many, `bytes` times as long together.
    fn times(self, tokens: usize, bytes: usize) -> Self {
        Self {
            count: self.count.saturating_mul(tokens),
            bytes: self.bytes.saturating_mul(bytes),
            ..self
        }
    }

    fn and(self, other: Self) -> Self {
        Self {
            count: self.count.saturating_add(other.count),
            bytes: self.bytes.saturating_add(other.bytes),
            longest: self.longest.max(other.longest),
        }
    }
}

impl Filter {
    /// The most that the filter makes of `tokens`, letters that take more in another case or stem aside; and whether
    /// making it takes from the budget.
    #[must_use]
    pub fn grows(&self, tokens: Size) -> (Size, bool) {
        let spent = |size| (size, true);
        match self {
            Self::Replace { pattern, with, .. } => {
                let most = |bytes| with.longest(pattern, bytes);
                spent(Size {
                    bytes: most(tokens.bytes),
                    longest: most(tokens.longest),
                    ..tokens
                })
            }
            Self::Fingerprint { max, .. } => {
                let longest = tokens.longest.max(max.saturating_mul(4));
                // One token, with separators between the words.
                (
                    Size {
                        bytes: longest,
                        longest,
                        ..tokens
                    },
                    false,
                )
            }
            Self::Overrides(stems) => {
                let stem = stems.values().map(String::len).max().unwrap_or(0);
                let stemmed = Size {
                    bytes: tokens
                        .bytes
                        .saturating_add(tokens.count.saturating_mul(stem)),
                    longest: tokens.longest.max(stem),
                    ..tokens
                };
                (stemmed, false)
            }
            // A folded letter can take four bytes, one that has two or more before.
            Self::Folded => spent(tokens.times(2, 3)),
            Self::Repeat => spent(tokens.times(2, 2)),
            Self::RepeatThai => {
                // Each sign for it takes three bytes, and can stand for the longest word.
                let repeats = tokens.bytes / 3;
                spent(tokens.and(Size {
                    count: repeats,
                    bytes: repeats.saturating_mul(tokens.longest),
                    ..tokens
                }))
            }
            // Each letter, of at least two bytes, alone and with the next.
            Self::CjkBigram(bigrams) if bigrams.stacks() => spent(Size {
                count: tokens.count.saturating_add(tokens.bytes),
                bytes: tokens.bytes.saturating_mul(3),
                longest: tokens.longest.saturating_mul(2),
            }),
            Self::Concatenate(concatenate) => spent(concatenate.most(tokens)),
            Self::Compound(compound) => spent(compound.most(tokens)),
            Self::Grams(grams) => spent(grams.most(tokens)),
            Self::Hunspell(hunspell) => spent(hunspell.most(tokens)),
            Self::Shingles(shingles) => spent(shingles.most(tokens)),
            Self::Captures { patterns, .. } => spent(captured(patterns, tokens)),
            Self::Common { .. } => {
                let pairs = Size {
                    count: tokens.count,
                    bytes: tokens.bytes.saturating_mul(2).saturating_add(tokens.count),
                    longest: tokens.longest.saturating_mul(2).saturating_add(1),
                };
                spent(tokens.and(pairs))
            }
            Self::Parts(_) | Self::PartsGraph(_) => {
                let count = tokens.bytes.saturating_mul(3).saturating_add(tokens.count);
                spent(Size {
                    count,
                    ..tokens.times(1, 4)
                })
            }
            Self::MinHash(hashes) => spent(hashes.most()),
            Self::Synonyms(synonyms) => spent(tokens.and(synonyms.most(tokens.count))),
            // Each word is as it was, or what the filters make of it.
            Self::Condition(condition) => {
                let filters = condition.filters.iter();
                let grown = filters.fold(tokens, |size, filter| filter.grows(size).0);
                spent(tokens.and(grown))
            }
            Self::Several(chains) => {
                let nothing = Size {
                    count: 0,
                    bytes: 0,
                    longest: 0,
                };
                spent(chains.iter().fold(nothing, |all, chain| {
                    let grown = chain
                        .iter()
                        .fold(tokens, |size, filter| filter.grows(size).0);
                    all.and(grown)
                }))
            }
            _ => (tokens, false),
        }
    }
}

#[cfg(test)]
mod tests;

/// The most that the groups of `patterns` take out of `tokens`, with the tokens themselves.
fn captured(patterns: &[JavaRegex], tokens: Size) -> Size {
    let groups: usize = patterns.iter().map(JavaRegex::groups).sum();
    let anywhere = patterns.iter().any(JavaRegex::looks_around);
    let places = if anywhere { tokens.longest + 1 } else { 1 };
    let texts = groups.saturating_mul(places).saturating_add(1);
    let count = tokens
        .bytes
        .saturating_mul(groups)
        .saturating_add(tokens.count);
    Size {
        count,
        ..tokens.times(1, texts)
    }
}
