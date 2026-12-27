//! OpenSearch's `HyperLogLog++` sketches as bytes (`AbstractHyperLogLogPlusPlus.writeTo`), which the values of an `hll`
//! field are (ADR 0394): the precision `p`, then either the 32-bit codes of a few hashes, or `2^p` registers.
//! <https://github.com/opensearch-project/OpenSearch/blob/3.10.1/server/src/main/java/org/opensearch/search/aggregations/metrics/AbstractHyperLogLogPlusPlus.java>

use std::{collections::BTreeSet, ops::RangeInclusive};

use base64::{Engine, engine::general_purpose};

use crate::{
    error::{ErrorKind, IndexError},
    mapping::binary,
};

/// The precisions that a sketch may have, and that of a field that names none.
pub const PRECISIONS: RangeInclusive<u32> = 4..=18;
pub const DEFAULT_PRECISION: u32 = 14;

/// The bits of a hash that its code keeps as they are.
const KEPT: u32 = 25;

/// What a sketch holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held {
    /// The codes of its hashes ([`encode`]).
    Codes(BTreeSet<u32>),
    /// The highest rank of the hashes of each register.
    Registers(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub precision: u32,
    pub held: Held,
}

/// Why bytes are no sketch.
#[derive(Debug, Clone, PartialEq)]
pub enum Broken {
    /// They end too early.
    Short,
    Wrong(IndexError),
}

impl Stored {
    /// The sketch that `text`, a value of an `hll` field, is.
    #[must_use]
    pub fn of_text(text: &str) -> Option<Self> {
        Self::read(&binary::decode(text)?).ok()
    }

    /// The text that [`Self::of_text`] reads.
    #[must_use]
    pub fn text(&self) -> String {
        general_purpose::STANDARD.encode(self.write())
    }

    /// Reads a sketch, whatever follows it.
    ///
    /// # Errors
    ///
    /// The bytes are none.
    pub fn read(bytes: &[u8]) -> Result<Self, Broken> {
        let mut rest = bytes;
        let precision = u32::try_from(number(&mut rest)?).unwrap_or(u32::MAX);
        let has_registers = match take::<1>(&mut rest)? {
            [0] => false,
            [1] => true,
            [other] => {
                let why = format!("unexpected byte [0x{other:02x}]");
                let error = IndexError::of_kind(ErrorKind::IllegalStateException, why);
                return Err(Broken::Wrong(error));
            }
        };
        if has_registers {
            check(precision)?;
            let registers = rest.get(..1 << precision).ok_or(Broken::Short)?;
            let highest = highest(precision);
            // Java's bytes have a sign.
            let ranks = registers.iter().map(|rank| match rank {
                0x80.. => 0,
                rank => (*rank).min(highest),
            });
            return Ok(Self {
                precision,
                held: Held::Registers(ranks.collect()),
            });
        }
        let count = number(&mut rest)?;
        if i32::try_from(count).is_err() {
            let error = IndexError::of_kind(ErrorKind::ArithmeticException, "integer overflow");
            return Err(Broken::Wrong(error));
        }
        check(precision)?;
        let codes = (0..count).map(|_| take(&mut rest).map(u32::from_be_bytes));
        Ok(Self {
            precision,
            held: Held::Codes(codes.collect::<Result<_, _>>()?),
        })
    }

    /// The bytes that [`Self::read`] reads.
    #[must_use]
    pub fn write(&self) -> Vec<u8> {
        let mut out = Vec::new();
        put(self.precision.into(), &mut out);
        match &self.held {
            Held::Codes(codes) => {
                out.push(0);
                put(u64::try_from(codes.len()).unwrap_or(u64::MAX), &mut out);
                out.extend(codes.iter().flat_map(|code| code.to_be_bytes()));
            }
            Held::Registers(ranks) => {
                out.push(1);
                out.extend(ranks);
            }
        }
        out
    }
}

/// Checks a `precision` as OpenSearch does when it makes a sketch.
fn check(precision: u32) -> Result<(), Broken> {
    let (least, most) = (PRECISIONS.start(), PRECISIONS.end());
    let limit = match precision {
        _ if precision < *least => format!(">= {least}"),
        _ if precision > *most => format!("<= {most}"),
        _ => return Ok(()),
    };
    let why = format!("precision must be {limit}");
    Err(Broken::Wrong(IndexError::illegal_argument(why)))
}

fn take<const N: usize>(rest: &mut &[u8]) -> Result<[u8; N], Broken> {
    let (first, after) = rest.split_first_chunk().ok_or(Broken::Short)?;
    *rest = after;
    Ok(*first)
}

/// A number in groups of seven bits, the lowest first.
fn number(rest: &mut &[u8]) -> Result<u64, Broken> {
    let mut number = 0;
    for shift in (0..u64::BITS).step_by(7) {
        let [byte] = take(rest)?;
        number |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            break;
        }
    }
    Ok(number)
}

fn put(mut number: u64, out: &mut Vec<u8>) {
    while number > 0x7f {
        out.push(u8::try_from(number & 0x7f).unwrap_or(0) | 0x80);
        number >>= 7;
    }
    out.push(u8::try_from(number).unwrap_or(0));
}

/// The register that `hash` falls into, and its rank there: one more than the zeros in front of the rest of its bits.
#[must_use]
pub fn place(hash: u64, precision: u32) -> (usize, u8) {
    let register = usize::try_from(hash >> (u64::BITS - precision)).unwrap_or(0);
    let zeros = (hash << precision).leading_zeros();
    let rank = u8::try_from(zeros + 1).unwrap_or(u8::MAX);
    (register, rank.min(highest(precision)))
}

/// The highest rank that a register has.
fn highest(precision: u32) -> u8 {
    u8::try_from(u64::BITS - precision + 1).unwrap_or(u8::MAX)
}

/// `hash` in 32 bits: its first 25, and when those behind the `precision` are all zeros, how many zeros follow.
#[must_use]
pub fn encode(hash: u64, precision: u32) -> u32 {
    let kept = u32::try_from(hash >> (u64::BITS - KEPT)).unwrap_or(0);
    if kept & ((1 << (KEPT - precision)) - 1) != 0 {
        return kept << 1;
    }
    let zeros = (hash << KEPT).leading_zeros().min(u64::BITS - KEPT);
    kept << 7 | (zeros + 1) << 1 | 1
}

/// As [`place`], for the hash that `code` stands for.
#[must_use]
pub fn place_of(code: u32, precision: u32) -> (usize, u8) {
    let (kept, rank) = if code & 1 == 1 {
        (code >> 7, (code >> 1 & 0x3f) + KEPT - precision)
    } else {
        (
            code >> 1,
            (code << (u32::BITS - 1 - KEPT + precision)).leading_zeros() + 1,
        )
    };
    let register = usize::try_from(kept >> (KEPT - precision)).unwrap_or(0);
    let rank = u8::try_from(rank).unwrap_or(u8::MAX);
    (register, rank.min(highest(precision)))
}

#[cfg(test)]
mod tests;
