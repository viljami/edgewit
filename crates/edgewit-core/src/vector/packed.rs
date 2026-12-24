//! Vectors as the whole numbers of a column: two `float`s, four `half_float`s, or eight bytes in each, the first in the
//! lowest bits. A column keeps such numbers as they are, in the order they came.

use std::array;

use num_traits::AsPrimitive;

use super::DataType;

/// 2^112: what a `half_float` is too small by when its bits are read as those of a `float`.
const HALF_SCALE: f32 = f32::from_bits((127 + 112) << 23);

/// The column's numbers for `vector`, as long as [`DataType::length`] says.
#[must_use]
pub fn pack(data_type: DataType, vector: &[f32]) -> Vec<u64> {
    match data_type {
        DataType::Float => join(vector, 2, |number| number.to_bits().into()),
        DataType::HalfFloat => join(vector, 4, |number| half_bits(number).into()),
        DataType::Byte | DataType::Binary => join(vector, 8, |number| byte(number).into()),
    }
}

fn join(vector: &[f32], each: u32, bits: impl Fn(f32) -> u64) -> Vec<u64> {
    let width = 64 / each;
    let chunks = vector.chunks(each as usize);
    chunks
        .map(|chunk| {
            let placed = chunk.iter().zip((0..64).step_by(width as usize));
            placed.fold(0, |word, (number, shift)| word | bits(*number) << shift)
        })
        .collect()
}

/// How many numbers of a column a vector of `length` numbers takes.
#[must_use]
pub fn words(data_type: DataType, length: usize) -> usize {
    length.div_ceil(match data_type {
        DataType::Float => 2,
        DataType::HalfFloat => 4,
        DataType::Byte | DataType::Binary => 8,
    })
}

/// The vector of `words`, into `vector`, which is as long as it.
pub fn unpack(data_type: DataType, words: &[u64], vector: &mut [f32]) {
    match data_type {
        DataType::Float => split::<4, 2>(words, vector, f32::from_le_bytes),
        DataType::HalfFloat => {
            split::<2, 4>(words, vector, |bits| of_half(u16::from_le_bytes(bits)));
        }
        DataType::Byte | DataType::Binary => {
            split::<1, 8>(words, vector, |bits| i8::from_le_bytes(bits).into());
        }
    }
}

fn split<const WIDTH: usize, const EACH: usize>(
    words: &[u64],
    vector: &mut [f32],
    read: impl Fn([u8; WIDTH]) -> f32,
) {
    let unpacked = |word: &u64| {
        let bytes = word.to_le_bytes();
        let (each, _) = bytes.as_chunks::<WIDTH>();
        array::from_fn::<f32, EACH, _>(|at| read(each[at]))
    };
    // Whole words by themselves, which the compiler turns into far faster code.
    let (whole, rest) = vector.as_chunks_mut::<EACH>();
    let (words, last) = words.split_at(whole.len().min(words.len()));
    for (word, numbers) in words.iter().zip(whole) {
        *numbers = unpacked(word);
    }
    for word in last {
        for (number, unpacked) in rest.iter_mut().zip(unpacked(word)) {
            *number = unpacked;
        }
    }
}

/// The bits of `number`, which a `half_float` holds.
fn half_bits(number: f32) -> u16 {
    let [_, _, _, sign] = (number.to_bits() & (1 << 31)).to_le_bytes();
    let [low, high, _, _] = ((number.abs() / HALF_SCALE).to_bits() >> 13).to_le_bytes();
    u16::from_le_bytes([low, high | sign])
}

fn of_half(bits: u16) -> f32 {
    let bits = u32::from(bits);
    let size = f32::from_bits((bits & 0x7FFF) << 13) * HALF_SCALE;
    f32::from_bits(size.to_bits() | (bits & 0x8000) << 16)
}

/// `number`, a whole one from -128 to 127, as the byte of an `i8`.
fn byte(number: f32) -> u8 {
    let whole: i8 = number.as_();
    whole.cast_unsigned()
}

#[cfg(test)]
mod tests;
