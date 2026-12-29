use rstest::rstest;

use super::{bytes, check};

#[rstest]
#[case::none("-1", None)]
#[case::nothing("0", Some(0))]
#[case::size("4kb", Some(4096))]
#[case::part("50%", Some(500))]
fn a_limit_is_a_size_or_a_part_of_the_memory(#[case] limit: &str, #[case] expected: Option<u64>) {
    assert_eq!(bytes(limit, Some(1000)), expected);
    assert_eq!(check("a", limit), Ok(()));
}

#[test]
fn a_part_of_an_unknown_memory_is_no_limit() {
    assert_eq!(bytes("50%", None), None);
}

#[rstest]
#[case::word(
    "x",
    "failed to parse setting [a] with value [x] as a size in bytes: unit is missing or unrecognized"
)]
#[case::no_unit(
    "10",
    "failed to parse setting [a] with value [10] as a size in bytes: unit is missing or unrecognized"
)]
#[case::more_than_all("200%", "percentage should be in [0-100], got [200]")]
#[case::negative("-5%", "percentage should be in [0-100], got [-5]")]
fn a_limit_cannot_be(#[case] limit: &str, #[case] expected: &str) {
    assert_eq!(check("a", limit), Err(expected.to_owned()));
}
