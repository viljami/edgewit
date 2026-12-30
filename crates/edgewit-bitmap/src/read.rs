//! The portable format, byte by byte. Every length comes from the request, so nothing is set aside before its bytes are there.

use crate::{Unreadable, container::Container};

/// The first number of a bitmap without runs, and of one with some.
const WITHOUT_RUNS: u32 = 12346;
const WITH_RUNS: u32 = 12347;
/// A part with more numbers has a bit for each that could be there.
const MOST_LISTED: usize = 4096;
/// With runs, a bitmap of fewer parts does not say where they start.
const FEWEST_PLACED: usize = 4;
/// The bytes of a part with a bit for each number.
const BITS: usize = 8192;

/// What Java reads the bytes from, which words one error.
#[derive(Clone, Copy)]
pub enum Source {
    Buffer,
    Stream,
}

/// The bytes that are left.
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], Unreadable> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or(Unreadable::Cut)?;
        self.0 = rest;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Unreadable> {
        let (taken, rest) = self.0.split_first_chunk().ok_or(Unreadable::Cut)?;
        self.0 = rest;
        Ok(*taken)
    }

    /// How many bitmaps of `int`s one of `long`s has. Java takes the number for a signed one.
    pub fn count(&mut self) -> Result<i64, Unreadable> {
        self.array().map(i64::from_le_bytes)
    }

    pub fn int(&mut self) -> Result<u32, Unreadable> {
        self.array().map(u32::from_le_bytes)
    }

    fn short(&mut self) -> Result<u16, Unreadable> {
        self.array().map(u16::from_le_bytes)
    }

    fn shorts(&mut self, count: usize) -> Result<Vec<u16>, Unreadable> {
        let (pairs, _) = self.take(2 * count)?.as_chunks();
        Ok(pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect())
    }

    /// The parts of a bitmap of `int`s, each with `high` added to its key.
    pub fn ints(&mut self, high: u64, from: Source) -> Result<Vec<(u64, Container)>, Unreadable> {
        let cookie = self.int()?;
        let has_runs = cookie & 0xffff == WITH_RUNS;
        if !has_runs && cookie != WITHOUT_RUNS {
            return Err(Unreadable::Wrong(match from {
                Source::Buffer => {
                    let cookie = cookie.cast_signed();
                    format!("I failed to find one of the right cookies. {cookie}")
                }
                Source::Stream => "I failed to find a valid cookie.".to_owned(),
            }));
        }
        let count = if has_runs {
            (cookie >> 16) + 1
        } else {
            self.int()?
        };
        let count = usize::try_from(count).unwrap_or(usize::MAX);
        if count > 1 << 16 {
            return Err(Unreadable::Wrong("Size too large".to_owned()));
        }
        let runs = if has_runs {
            self.take(count.div_ceil(8))?
        } else {
            &[]
        };
        let heads = self.shorts(2 * count)?;
        if !has_runs || count >= FEWEST_PLACED {
            // Where each part starts: they follow each other.
            self.take(4 * count)?;
        }
        let (heads, _) = heads.as_chunks::<2>();
        let mut parts = Vec::with_capacity(count);
        for (at, [key, last]) in heads.iter().enumerate() {
            let is_run = runs
                .get(at / 8)
                .is_some_and(|byte| byte >> (at % 8) & 1 == 1);
            let part = if is_run {
                self.runs()?
            } else {
                self.numbers(usize::from(*last) + 1)?
            };
            parts.push((high | u64::from(*key), part));
        }
        // Java looks for a key as if they were in order, which only a broken bitmap's are not.
        parts.sort_by_key(|(key, _)| *key);
        Ok(parts)
    }

    fn numbers(&mut self, count: usize) -> Result<Container, Unreadable> {
        if count <= MOST_LISTED {
            return self.shorts(count).map(Container::Listed);
        }
        let (words, _) = self.take(BITS)?.as_chunks();
        let words = words.iter().map(|word| u64::from_le_bytes(*word));
        Ok(Container::Bits(words.collect()))
    }

    fn runs(&mut self) -> Result<Container, Unreadable> {
        let count = usize::from(self.short()?);
        let runs = self.shorts(2 * count)?;
        let (runs, _) = runs.as_chunks::<2>();
        let runs = runs
            .iter()
            .map(|[start, more]| *start..=start.saturating_add(*more));
        Ok(Container::Runs(runs.collect()))
    }
}
