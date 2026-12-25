//! `min_hash`, after Lucene 10.6's `MinHashFilter`: the smallest hashes of the words of a text instead of the words, so
//! that texts with many words in common have many tokens in common.

use std::collections::BTreeSet;

use super::{define::positive, growth::Size};
use crate::{
    analysis::{
        params::Params,
        refusal::Refusal,
        token::{Reads, Token, Tokens},
    },
    error::IndexError,
    murmur::murmur3,
};

const KIND: &str = "MIN_HASH";

/// What OpenSearch lets `hash_count * bucket_count * hash_set_size` be.
const MOST_TOKENS: i64 = 16_384;

/// The UTF-16 units of a token.
const UNITS: usize = 8;

/// A hash: its high half, which counts first, and its low half.
type Hash = (u64, u64);

/// The settings of a `min_hash`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinHash {
    /// How many times each word is hashed.
    hashes: usize,
    /// Into how many ranges the hashes are divided.
    buckets: usize,
    /// How many hashes each range keeps.
    kept: usize,
    /// Whether an empty range takes the hash of the next one that has any.
    rotates: bool,
}

impl MinHash {
    /// # Errors
    ///
    /// OpenSearch's error for a number that is not above 0, or too many tokens.
    pub fn define(params: &Params) -> Result<Self, Refusal> {
        let hashes = params.int("hash_count")?.unwrap_or(1);
        let buckets = params.int("bucket_count")?.unwrap_or(512);
        let kept = params.int("hash_set_size")?.unwrap_or(1);
        let most = i64::from(hashes)
            .saturating_mul(i64::from(buckets))
            .saturating_mul(i64::from(kept));
        if most > MOST_TOKENS {
            return Err(IndexError::illegal_argument(format!(
                "[min_hash] hash_count * bucket_count * hash_set_size must be less than or equal to: [{MOST_TOKENS}] \
                 but was [{most}]"
            ))
            .into());
        }
        Ok(Self {
            hashes: positive(hashes, "hashCount")?,
            buckets: positive(buckets, "bucketCount")?,
            kept: positive(kept, "hashSetSize")?,
            // Java's `Boolean.parseBoolean`: any other text is `false`.
            rotates: params
                .string("with_rotation")
                .map_or(buckets > 1, |text| text.eq_ignore_ascii_case("true")),
        })
    }

    /// The most that it makes of a text.
    pub fn most(&self) -> Size {
        let count = self.hashes * self.buckets * self.kept;
        let longest = UNITS * 3;
        Size {
            count,
            bytes: count * longest,
            longest,
        }
    }

    pub fn apply(&self, tokens: &mut Tokens<'_>) {
        let (steps, after) = tokens.take();
        // Lucene has the end of the last word, not of the text.
        let Some(end) = steps.last().map(|(_, token)| token.end) else {
            tokens.end = after;
            return;
        };
        let words: Vec<Hash> = steps.iter().map(|(_, token)| hash(&token.text)).collect();
        let mut found = Vec::new();
        for number in (0_u32..).take(self.hashes) {
            for hash in self.smallest(&words, number) {
                let token = Token {
                    text: self.text(number, hash),
                    position: 0,
                    start: 0,
                    end,
                    kind: KIND,
                    length: 1,
                    keyword: false,
                };
                if !tokens.budget.spend(token.text.len()) {
                    break;
                }
                found.push((u32::from(found.is_empty()), token));
            }
        }
        tokens.reads = Reads::End;
        tokens.put(found, after);
    }

    /// The smallest hashes of each range, when the words are hashed for the `number`th time.
    fn smallest(&self, words: &[Hash], number: u32) -> Vec<Hash> {
        let (low, high) = murmur3(&number.to_be_bytes());
        let again = |half: u64, other: u64| half.wrapping_mul(37).wrapping_add(other);
        let width = (1_u64 << 32).div_ceil(u64::try_from(self.buckets).unwrap_or(u64::MAX));
        let mut buckets = vec![BTreeSet::new(); self.buckets];
        for word in words {
            let hash = (again(word.0, high), again(word.1, low));
            let bucket = usize::try_from((hash.0 >> 32) / width).unwrap_or(usize::MAX);
            self.keep(&mut buckets[bucket], hash);
        }
        if self.rotates && self.kept == 1 {
            fill(&mut buckets);
        }
        buckets.into_iter().flatten().collect()
    }

    /// Lucene's `FixedSizeTreeSet.add`: a full set gives its largest up for a smaller hash, also for one that it has.
    fn keep(&self, set: &mut BTreeSet<Hash>, hash: Hash) {
        if set.len() >= self.kept {
            if set.last().is_some_and(|last| hash >= *last) {
                return;
            }
            set.pop_last();
        }
        set.insert(hash);
    }

    /// The bits of `hash` as UTF-16 units, after its `number` when there are several; a half of a pair alone is `U+FFFD`,
    /// as in Lucene's index.
    fn text(&self, number: u32, (high, low): Hash) -> String {
        let bits = u128::from(high) << 64 | u128::from(low);
        let bits = if self.hashes > 1 {
            u128::from(number) << 96 | bits >> 32
        } else {
            bits
        };
        let bytes = bits.to_be_bytes();
        let units = bytes
            .chunks_exact(2)
            .map(|unit| u16::from_be_bytes([unit[0], unit[1]]));
        char::decode_utf16(units)
            .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    }
}

/// Gives each empty range the hash of the next that has one, around the end.
fn fill(buckets: &mut [BTreeSet<Hash>]) {
    let mut next = buckets.iter().find_map(|bucket| bucket.first().copied());
    for bucket in buckets.iter_mut().rev() {
        match bucket.first() {
            Some(hash) => next = Some(*hash),
            None => bucket.extend(next),
        }
    }
}

/// Lucene's hash of a word, its high half first.
fn hash(word: &str) -> Hash {
    let bytes: Vec<u8> = word.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let (low, high) = murmur3(&bytes);
    (high, low)
}
