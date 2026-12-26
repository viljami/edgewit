//! Fields in a row.

use std::io::Cursor;

use rstest::rstest;

use super::*;

#[rstest]
#[case::small(&[0x7f], Some(127))]
#[case::two_bytes(&[0x96, 0x01], Some(150))]
#[case::largest(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01], Some(u64::MAX))]
#[case::endless(&[0xff; 11], None)]
#[case::cut_off(&[0x96], None)]
fn a_number_has_seven_bits_in_each_byte(#[case] bytes: &[u8], #[case] expected: Option<u64>) {
    assert_eq!(number(&mut Cursor::new(bytes)).ok(), expected);
}

#[test]
fn a_message_has_its_fields_and_nothing_after_them() {
    let bytes = [
        0x08, 5, // number 1: 5
        0x12, 2, b'h', b'i', // number 2: two bytes
        0x12, 1, b'x', // the same once more
        0x1d, 1, 2, 3, 4, // number 3: four bytes
        0x21, 1, 2, 3, 4, 5, 6, 7, 8, // number 4: eight bytes
        0x08, 9, // of another message
    ];
    let mut from = Cursor::new(bytes);
    let mut message = Message::new(&mut from, 23).unwrap();
    let field = |number, value| Some(Field { number, value });
    assert_eq!(message.next().unwrap(), field(1, Value::Number(5)));
    assert_eq!(message.next().unwrap(), field(2, Value::Bytes(2)));
    assert_eq!(message.text(2).unwrap(), "hi");
    assert_eq!(message.next().unwrap(), field(2, Value::Bytes(1)));
    message.pass(Value::Bytes(1)).unwrap();
    assert_eq!(message.next().unwrap(), field(3, Value::Four([1, 2, 3, 4])));
    message.pass(Value::Four([1, 2, 3, 4])).unwrap();
    assert_eq!(
        message.next().unwrap(),
        field(4, Value::Eight([1, 2, 3, 4, 5, 6, 7, 8]))
    );
    assert_eq!(message.next().unwrap(), None);
}

#[rstest]
#[case::unknown_kind(&[0x0b, 1])]
#[case::longer_than_the_message(&[0x0a, 3, 1, 2])]
#[case::cut_off(&[0x0d, 1, 2])]
fn damaged_fields_are_refused(#[case] bytes: &[u8]) {
    let mut from = Cursor::new(bytes);
    let mut message = Message::new(&mut from, 4).unwrap();
    assert!(message.next().is_err());
}

#[test]
fn a_message_cannot_end_after_every_file() {
    let mut from = Cursor::new([0, 0]);
    from.set_position(1);
    assert!(Message::new(&mut from, u64::MAX).is_err());
}
