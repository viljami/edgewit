use rstest::rstest;

use super::{check, check_key, check_value};

const INVALID: &str =
    "Text contains invalid characters (quotes, backslashes, or HTML tags are not allowed)";

#[rstest]
#[case::missing(None, "Text cannot be null")]
#[case::empty(Some(""), "Text cannot be empty")]
#[case::too_long(Some("abcdef"), "Text exceeds maximum length of 5 characters")]
#[case::too_long_in_utf16(Some("ab😀😀"), "Text exceeds maximum length of 5 characters")]
#[case::quote(Some("a\"b"), INVALID)]
#[case::backslash(Some("a\\b"), INVALID)]
#[case::tag(Some("a<b"), INVALID)]
#[case::end_of_tag(Some("a>b"), INVALID)]
fn a_text_that_is_refused(#[case] text: Option<&str>, #[case] why: &str) {
    assert_eq!(check(text, 5), Err(why.to_owned()));
}

#[rstest]
#[case::longest("ab'cd")]
#[case::pairs("a😀😀")]
#[case::quote_and_line_end("a\n\"")]
fn a_text_that_is_taken(#[case] text: &str) {
    assert_eq!(check(Some(text), 5), Ok(text));
}

#[rstest]
#[case::line_end(
    "a\nb",
    Err("Text contains reserved characters (newline is not allowed in QuerySet values)")
)]
#[case::return_char(
    "a\rb",
    Err("Text contains reserved characters (newline is not allowed in QuerySet values)")
)]
#[case::tag("a<b", Err(INVALID))]
#[case::tab("a\tb", Ok(()))]
fn a_value_is_one_line(#[case] text: &str, #[case] expected: Result<(), &str>) {
    assert_eq!(check_value(text), expected.map_err(str::to_owned));
}

#[rstest]
#[case::empty("", Err("Key cannot be empty"))]
#[case::longest(&"k".repeat(50), Ok(()))]
#[case::too_long(&"k".repeat(51), Err("Key exceeds maximum length of 50 characters"))]
#[case::line_end(
    "a\nb",
    Err("Key contains reserved characters (newline is not allowed in QuerySet keys)")
)]
#[case::space_before(" a", Err("Key cannot have leading or trailing whitespace"))]
#[case::space_after("a ", Err("Key cannot have leading or trailing whitespace"))]
#[case::space_inside("a b", Ok(()))]
fn a_name_of_a_field(#[case] key: &str, #[case] expected: Result<(), &str>) {
    assert_eq!(check_key(key), expected.map_err(str::to_owned));
}
