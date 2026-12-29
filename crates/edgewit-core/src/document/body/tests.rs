use rstest::rstest;

use super::parse;

const NO_OBJECT: &str =
    "Compressor detection can only be called on some xcontent bytes or compressed xcontent bytes";

/// The types are those of OpenSearch 3.10.1.
#[rstest]
#[case::a_word("abc", "not_x_content_exception", NO_OBJECT)]
#[case::a_list(" [1]", "not_x_content_exception", NO_OBJECT)]
#[case::a_text("\"x\"", "not_x_content_exception", NO_OBJECT)]
#[case::cut(
    "{\"a\":",
    "unexpected_end_of_input_exception",
    "EOF while parsing a value at line 1 column 5"
)]
#[case::cut_in_a_text(
    "{\"a\":\"x",
    "unexpected_end_of_input_exception",
    "EOF while parsing a string at line 1 column 7"
)]
#[case::two(
    "{\"a\":1}\n{\"b\":2}",
    "illegal_argument_exception",
    "Malformed content, found extra data after parsing: START_OBJECT"
)]
#[case::a_list_after(
    "{\"a\":1} [1]",
    "illegal_argument_exception",
    "Malformed content, found extra data after parsing: START_ARRAY"
)]
#[case::a_number_after(
    "{\"a\":1} -5",
    "illegal_argument_exception",
    "Malformed content, found extra data after parsing: VALUE_NUMBER"
)]
#[case::a_text_after(
    "{\"a\":1} \"x\"",
    "illegal_argument_exception",
    "Malformed content, found extra data after parsing: VALUE_STRING"
)]
#[case::a_word_after(
    "{\"a\":1} x",
    "json_parse_exception",
    "trailing characters at line 1 column 9"
)]
#[case::one_comma_more(
    "{\"a\":1,}",
    "json_parse_exception",
    "trailing comma at line 1 column 8"
)]
#[case::on_the_second_line(
    "{\"a\":\n  nope}",
    "json_parse_exception",
    "expected ident at line 2 column 4"
)]
fn the_cause_says_what_is_wrong(#[case] body: &str, #[case] kind: &str, #[case] reason: &str) {
    let error = parse(body.as_bytes()).unwrap_err();

    assert_eq!(error.reason, "failed to parse");
    let cause = error.detail.unwrap().caused_by.unwrap();
    assert_eq!((cause.kind.as_str(), &*cause.reason), (kind, reason));
}
