use rstest::rstest;

use super::{UNFINISHED, decode};

#[rstest]
#[case::nothing("", b"")]
#[case::blank(" \n", b"")]
#[case::one_byte("/w==", b"\xff")]
#[case::two_bytes("+/8=", b"\xfb\xff")]
#[case::three_bytes("Az09", b"\x03\x3d\x3d")]
#[case::blanks_between_groups(" YWJj \n ZGU= ", b"abcde")]
#[case::groups_after_padding("YQ==YmM=ZGVm", b"abcdef")]
fn texts(#[case] text: &str, #[case] bytes: &[u8]) {
    assert_eq!(decode(text).unwrap(), bytes);
}

#[rstest]
#[case::no_letter("%%", "Illegal character '%' (code 0x25) in base64 content")]
#[case::later("YWJj%", "Illegal character '%' (code 0x25) in base64 content")]
#[case::third("ab%", "Illegal character '%' (code 0x25) in base64 content")]
#[case::beyond_ascii("abé", "Illegal character 'Ã' (code 0xc3) in base64 content")]
#[case::control("ab\u{7f}", "Illegal character (code 0x7f) in base64 content")]
#[case::of_an_address("a-_b", "Illegal character '-' (code 0x2d) in base64 content")]
#[case::one_letter("a", "Illegal character '\"' (code 0x22) in base64 content")]
#[case::half_the_padding("ab=", "Illegal character '\"' (code 0x22) in base64 content")]
#[case::letter_in_the_padding("ab=c", "Illegal character 'c' (code 0x63) in base64 content")]
#[case::two_letters("ab", UNFINISHED)]
#[case::three_letters("abc", UNFINISHED)]
#[case::only_padding(
    "=",
    "Unexpected padding character ('=') as character #1 of 4-char base64 unit: padding only legal as 3rd or 4th character"
)]
#[case::early_padding(
    "a=",
    "Unexpected padding character ('=') as character #2 of 4-char base64 unit: padding only legal as 3rd or 4th character"
)]
#[case::blank_in_a_group(
    "a bc",
    "Illegal white space character (code 0x20) as character #2 of 4-char base64 unit: can only used between units"
)]
#[case::line_in_a_group(
    "ab\ncd",
    "Illegal white space character (code 0xa) as character #3 of 4-char base64 unit: can only used between units"
)]
fn refusals(#[case] text: &str, #[case] reason: &str) {
    assert_eq!(decode(text).unwrap_err(), reason);
}
