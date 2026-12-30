//! Sets of whole numbers in the [portable format](https://github.com/RoaringBitmap/RoaringFormatSpec) that the libraries of
//! Roaring bitmaps for Java, Python, Go and C share. A set is read once and then asked for its numbers.

#![forbid(unsafe_code)]

mod container;
mod read;

use container::Container;

/// A set of whole numbers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bitmap {
    /// The numbers whose upper 48 bits are the same, by these bits.
    parts: Vec<(u64, Container)>,
    width: Width,
}

/// How long the numbers of a [`Bitmap`] are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Width {
    #[default]
    Int,
    Long,
}

/// Why bytes are no bitmap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unreadable {
    /// They end too early.
    Cut,
    /// They say something else, as `RoaringBitmap` puts it.
    Wrong(String),
}

impl Bitmap {
    /// The set of `int`s in `bytes`. What comes after it is not looked at.
    ///
    /// # Errors
    ///
    /// The bytes are cut short, or are none of a bitmap.
    pub fn of_ints(bytes: &[u8]) -> Result<Self, Unreadable> {
        let parts = read::Reader(bytes).ints(0, read::Source::Buffer)?;
        let width = Width::Int;
        Ok(Self { parts, width })
    }

    /// The set of `long`s in `bytes`, as `Roaring64NavigableMap.serializePortable` writes it.
    ///
    /// # Errors
    ///
    /// Those of [`Self::of_ints`].
    pub fn of_longs(bytes: &[u8]) -> Result<Self, Unreadable> {
        let mut reader = read::Reader(bytes);
        let mut parts = Vec::new();
        for _ in 0..reader.count()? {
            let high = u64::from(reader.int()?) << 16;
            parts.extend(reader.ints(high, read::Source::Stream)?);
        }
        parts.sort_by_key(|(key, _)| *key);
        let width = Width::Long;
        Ok(Self { parts, width })
    }

    /// Whether `number` is in the set.
    #[must_use]
    pub fn contains(&self, number: i64) -> bool {
        let bits = match self.width {
            Width::Int => match i32::try_from(number) {
                Ok(number) => u64::from(number.cast_unsigned()),
                Err(_) => return false,
            },
            Width::Long => number.cast_unsigned(),
        };
        let (high, low) = split(bits);
        let found = self.parts.binary_search_by_key(&high, |(key, _)| *key);
        found.is_ok_and(|at| self.parts[at].1.contains(low))
    }

    /// How many numbers are in the set.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.parts.iter().map(|(_, part)| part.len()).sum()
    }

    /// Whether no number is in the set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The numbers, those from 0 on first, then the negative ones.
    pub fn iter(&self) -> impl Iterator<Item = i64> {
        let width = self.width;
        self.parts.iter().flat_map(move |(key, part)| {
            part.iter().map(move |low| {
                let bits = key << 16 | u64::from(low);
                match (width, u32::try_from(bits)) {
                    (Width::Int, Ok(bits)) => i64::from(bits.cast_signed()),
                    _ => bits.cast_signed(),
                }
            })
        })
    }
}

/// The upper 48 bits of `bits`, and the lower 16.
fn split(bits: u64) -> (u64, u16) {
    let [.., first, second] = bits.to_be_bytes();
    (bits >> 16, u16::from_be_bytes([first, second]))
}

#[cfg(test)]
mod tests;
