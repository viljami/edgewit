//! Examples from <https://protobuf.dev/programming-guides/encoding/> where it has one.

use rstest::rstest;

use super::{Fields, Malformed, Value, push_bytes, push_integer};

fn fields(message: &[u8]) -> Result<Vec<(u64, Value<'_>)>, Malformed> {
    Fields::new(message).collect()
}

#[rstest]
#[case::varint(&[0x08, 0x96, 0x01], 1, Value::Varint(150))]
#[case::negative(&[0x18, 0xfe, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01], 3, Value::Varint(u64::MAX - 1))]
#[case::text(&[0x12, 0x07, 0x74, 0x65, 0x73, 0x74, 0x69, 0x6e, 0x67], 2, Value::Bytes(b"testing"))]
#[case::fixed64(&[0x11, 1, 2, 0, 0, 0, 0, 0, 0], 2, Value::Fixed64(513))]
#[case::fixed32(&[0x15, 1, 2, 3, 4], 2, Value::Fixed32)]
#[case::large_number(&[0x82, 0x01, 0x00], 16, Value::Bytes(b""))]
fn a_field_has_a_number_and_a_value(
    #[case] message: &[u8],
    #[case] number: u64,
    #[case] value: Value<'_>,
) {
    assert_eq!(fields(message), Ok(vec![(number, value)]));
    // The next field starts where this one ended.
    let twice = [message, message].concat();
    assert_eq!(fields(&twice), Ok(vec![(number, value); 2]));
    for end in 1..message.len() {
        assert_eq!(fields(&message[..end]), Err(Malformed), "cut at {end}");
    }
}

#[rstest]
#[case::group(&[0x0b])]
#[case::endless_varint(&[0x08, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01])]
#[case::length_past_the_end(&[0x0a, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01])]
fn what_is_no_field_ends_the_message(#[case] message: &[u8]) {
    let read: Vec<_> = Fields::new(message).collect();
    assert_eq!(read, [Err(Malformed)]);
}

#[rstest]
#[case(0, 0)]
#[case(1, -1)]
#[case(2, 1)]
#[case(3, -2)]
#[case(0xffff_fffe, 0x7fff_ffff)]
#[case(0xffff_ffff, -0x8000_0000)]
fn signed_numbers_zigzag(#[case] encoded: u64, #[case] number: i32) {
    assert_eq!(Value::Varint(encoded).sint32(), Ok(number));
}

#[test]
fn a_uint32_keeps_its_low_half() {
    assert_eq!(Value::Varint((7 << 32) | 5).uint32(), Ok(5));
}

#[test]
fn repeated_numbers_come_packed_or_one_by_one() {
    let mut numbers = Vec::new();
    Value::Bytes(&[3, 0x8e, 0x02])
        .varints(&mut numbers)
        .unwrap();
    Value::Varint(4).varints(&mut numbers).unwrap();
    assert_eq!(numbers, [3, 270, 4]);

    let packed = [1_u64.to_le_bytes(), 2_u64.to_le_bytes()].concat();
    let mut numbers = Vec::new();
    Value::Bytes(&packed).fixed64s(&mut numbers).unwrap();
    Value::Fixed64(3).fixed64s(&mut numbers).unwrap();
    assert_eq!(numbers, [1, 2, 3]);

    assert_eq!(
        Value::Bytes(&packed[..9]).fixed64s(&mut numbers),
        Err(Malformed)
    );
    assert_eq!(Value::Bytes(&[0x80]).varints(&mut numbers), Err(Malformed));
}

#[test]
fn a_field_of_another_type_is_malformed() {
    assert_eq!(Value::Varint(1).bytes(), Err(Malformed));
    assert_eq!(Value::Varint(1).double(), Err(Malformed));
    assert_eq!(Value::Bytes(b"").varint(), Err(Malformed));
}

#[test]
fn what_is_written_reads_back() {
    let mut message = Vec::new();
    push_integer(&mut message, 1, 150);
    push_integer(&mut message, 3, u64::MAX);
    push_bytes(&mut message, 2, &[b'x'; 200]);
    let long = [b'x'; 200];
    let expected = vec![
        (1, Value::Varint(150)),
        (3, Value::Varint(u64::MAX)),
        (2, Value::Bytes(&long)),
    ];
    assert_eq!(fields(&message), Ok(expected));
}
