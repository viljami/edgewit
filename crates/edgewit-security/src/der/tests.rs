use rstest::rstest;

use super::*;

#[rstest]
#[case::short(&[0x02, 1, 7], Some(&[7][..]))]
#[case::empty(&[0x02, 0], Some(&[][..]))]
#[case::other_tag(&[0x03, 1, 7], None)]
#[case::cut(&[0x02, 2, 7], None)]
#[case::no_length(&[0x02], None)]
#[case::length_of_no_bytes(&[0x02, 0x80, 7], None)]
#[case::length_of_four_bytes(&[0x02, 0x84, 0, 0, 0, 1, 7], Some(&[7][..]))]
#[case::length_too_long(&[0x02, 0x85, 0, 0, 0, 0, 1, 7], None)]
fn a_value_is_read_only_whole(#[case] bytes: &[u8], #[case] expected: Option<&[u8]>) {
    assert_eq!(Reader(bytes).value(INTEGER), expected);
}

#[test]
fn values_follow_each_other_and_may_be_long() {
    let long = [
        &[0x30, 0x82, 0x01, 0x02][..],
        &[9; 258],
        &[0x02, 0x81, 0x81],
        &[1; 129],
        &[0x02, 2, 0, 200],
    ]
    .concat();
    let mut reader = Reader(&long);
    assert_eq!(reader.value(SEQUENCE), Some(&[9; 258][..]));
    assert_eq!(reader.value(INTEGER), Some(&[1; 129][..]));
    assert_eq!(reader.unsigned(), Some(&[200][..]));
    assert!(reader.0.is_empty());
}
