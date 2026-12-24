//! What a column holds of a vector, and that it reads as it was written.

use rstest::rstest;

use super::{pack, unpack};
use crate::vector::DataType;

#[rstest]
#[case::floats(DataType::Float, &[1.0, -2.0, 0.5], &[0xC000_0000_3F80_0000, 0x3F00_0000])]
#[case::halves(DataType::HalfFloat, &[1.0, -2.0, 0.0, 65504.0, 0.5], &[0x7BFF_0000_C000_3C00, 0x3800])]
#[case::bytes(DataType::Byte, &[1.0, -1.0, 127.0, -128.0, 0.0, 0.0, 0.0, 2.0, 3.0], &[0x0200_0000_807F_FF01, 3])]
#[case::bits(DataType::Binary, &[7.0], &[7])]
fn a_vector_is_packed_from_the_lowest_bits(
    #[case] data_type: DataType,
    #[case] vector: &[f32],
    #[case] words: &[u64],
) {
    assert_eq!(pack(data_type, vector), words);

    let mut read = vec![f32::NAN; vector.len()];
    unpack(data_type, words, &mut read);
    assert_eq!(read, vector);
}

#[test]
fn a_half_float_below_the_usual_ones_is_kept() {
    let least = 2.0_f32.powi(-24);
    let vector = [least, -least, 1023.0 * least, -0.0];

    let mut read = [f32::NAN; 4];
    unpack(
        DataType::HalfFloat,
        &pack(DataType::HalfFloat, &vector),
        &mut read,
    );

    assert_eq!(read.map(f32::to_bits), vector.map(f32::to_bits));
}
