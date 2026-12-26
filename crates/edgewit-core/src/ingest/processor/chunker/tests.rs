//! Where texts are cut. The parts are those of OpenSearch 3.10.1, unless a test says something else.

use rstest::rstest;
use serde_json::json;

use super::*;

const TEXT: &str = "Hello, world! This is an Example-text with 12.5 numbers;  and  spaces. 😀 end\n\nNext paragraph\nline.\n\n";
const LINKS: &str = "mail me@x.org or http://a.b/c?d=1 I.B.M. O'Neil AT&T wi-fi";

fn chunker(algorithm: &Value) -> Result<Chunker, String> {
    Chunker::parse(algorithm.as_object().unwrap())
}

/// The parts of a document with `texts`.
fn parts(algorithm: &Value, texts: &[&str]) -> Vec<String> {
    let chunker = chunker(algorithm).unwrap();
    let count = texts.iter().filter(|text| !text.is_empty()).count();
    let mut limit = chunker.limit(count, 10_000);
    let mut parts = Vec::new();
    for text in texts {
        chunker.cut(text, &mut limit, &mut parts).unwrap();
    }
    parts
}

#[rstest]
#[case::standard("standard", TEXT, &["Hello, world! This ", "is an Example-", "text with 12.5 ", "numbers;  and  spaces. ", "😀 end\n\nNext ", "paragraph\nline.\n\n"])]
#[case::standard_links("standard", LINKS, &["mail me@x.org ", "or http://a.b/", "c?d=1 ", "I.B.M. O'Neil AT&", "T wi-fi"])]
#[case::letter("letter", LINKS, &["mail me@x.", "org or http://", "a.b/c?", "d=1 I.B.", "M. O'Neil ", "AT&T wi-", "fi"])]
#[case::lowercase("lowercase", TEXT, &["Hello, world! This ", "is an Example-", "text with 12.5 numbers;  ", "and  spaces. 😀 end\n\n", "Next paragraph\nline.\n\n"])]
#[case::whitespace("whitespace", LINKS, &["mail me@x.org or ", "http://a.b/c?d=1 I.B.M. O'Neil ", "AT&T wi-fi"])]
#[case::links("uax_url_email", LINKS, &["mail me@x.org or ", "http://a.b/c?d=1 I.B.M. O'Neil ", "AT&T wi-", "fi"])]
#[case::classic("classic", LINKS, &["mail me@x.org or ", "http://a.b/c?", "d=1 I.B.M. ", "O'Neil AT&T wi-", "fi"])]
fn a_part_has_so_many_words(
    #[case] tokenizer: &str,
    #[case] text: &str,
    #[case] expected: &[&str],
) {
    let algorithm = json!({"fixed_token_length": {"token_limit": 3, "tokenizer": tokenizer}});
    assert_eq!(parts(&algorithm, &[text]), expected);
}

#[test]
fn parts_of_words_share_some_when_they_overlap() {
    let overlapping = |size: usize, rate: f64| json!({"fixed_token_length": {"token_limit": size, "overlap_rate": rate}});
    let half = [
        "Hello, world! This is ",
        "This is an Example-",
        "an Example-text with ",
        "text with 12.5 numbers;  ",
        "12.5 numbers;  and  spaces. ",
        "and  spaces. 😀 end\n\n",
        "😀 end\n\nNext paragraph\n",
        "Next paragraph\nline.\n\n",
    ];
    assert_eq!(parts(&overlapping(4, 0.5), &[TEXT]), half);
    // A third of three words is less than one.
    let none = json!({"fixed_token_length": {"token_limit": 3}});
    assert_eq!(parts(&overlapping(3, 0.3), &[TEXT]), parts(&none, &[TEXT]));
}

#[rstest]
#[case::one_text(&["x y z w v u"], &["x ", "y ", "z ", "w v u"])]
#[case::empty_text(&["", "x y z w v u"], &["x ", "y ", "z ", "w v u"])]
#[case::two_texts(&["a b c d", "x y z w v u"], &["a ", "b ", "c d", "x y z w v u"])]
// OpenSearch starts to cut again once more texts than the limit have come.
#[case::more_texts(&["one", "two", "three", "four", "five six", "seven eight"], &["one", "two", "three", "four", "five six", "seven eight"])]
fn a_document_has_so_many_parts(#[case] texts: &[&str], #[case] expected: &[&str]) {
    let algorithm = json!({"fixed_token_length": {"token_limit": 1, "max_chunk_limit": 4}});
    assert_eq!(parts(&algorithm, texts), expected);
}

#[test]
fn a_document_has_a_hundred_parts_unless_told_otherwise() {
    let text = "w ".repeat(150);
    let count =
        |parameters: Value| parts(&json!({"fixed_token_length": parameters}), &[&text]).len();
    assert_eq!(count(json!({"token_limit": 1})), 100);
    assert_eq!(count(json!({"token_limit": 1, "max_chunk_limit": -1})), 150);
    assert_eq!(count(json!({"token_limit": 50, "max_chunk_limit": 1})), 1);
    assert_eq!(count(json!({})), 1, "384 words");
}

#[rstest]
#[case::paragraphs(json!({}), &[TEXT], &["Hello, world! This is an Example-text with 12.5 numbers;  and  spaces. 😀 end\n\n", "Next paragraph\nline.\n\n"])]
#[case::empty_parts(json!({}), &["\n\n\n\nx"], &["\n\n", "\n\n", "x"])]
#[case::several(json!({}), &["x\n\ny", "z"], &["x\n\n", "y", "z"])]
#[case::limited(json!({"delimiter": ".", "max_chunk_limit": 3}), &["a.b.c.d.e."], &["a.", "b.", "c.d.e."])]
#[case::limited_together(json!({"delimiter": ".", "max_chunk_limit": 3}), &["a.b.c.d", "e.f.g"], &["a.", "b.c.d", "e.f.g"])]
#[case::room_for_the_last(json!({"delimiter": ".", "max_chunk_limit": 6}), &["a.b", "c", "d.e.f"], &["a.", "b", "c", "d.", "e.", "f"])]
#[case::none(json!({"delimiter": "."}), &["no"], &["no"])]
fn a_part_ends_with_the_delimiter(
    #[case] parameters: Value,
    #[case] texts: &[&str],
    #[case] expected: &[&str],
) {
    assert_eq!(parts(&json!({"delimiter": parameters}), texts), expected);
}

#[rstest]
#[case::as_long(json!({"char_limit": 10}), &["0123456789"], &["0123456789"])]
#[case::one_more(json!({"char_limit": 10}), &["01234567890"], &["0123456789", "0"])]
#[case::two_units(json!({"char_limit": 10}), &["12345678😀😀x"], &["12345678😀", "😀x"])]
#[case::accent(json!({"char_limit": 10}), &["123456789é2345"], &["123456789é", "2345"])]
// OpenSearch cuts the character in two.
#[case::not_within(json!({"char_limit": 2}), &["a😀b"], &["a", "😀", "b"])]
#[case::limited(json!({"char_limit": 2, "max_chunk_limit": 2}), &["abcdef"], &["ab", "cdef"])]
#[case::one_at_least(json!({"char_limit": 1}), &["😀😀"], &["😀", "😀"])]
#[case::overlapping(json!({"char_limit": 10, "overlap_rate": 0.25, "max_chunk_limit": 3}), &["Hello, world! This is it"], &["Hello, wor", "orld! This", "is is it"])]
fn a_part_has_so_many_characters(
    #[case] parameters: Value,
    #[case] texts: &[&str],
    #[case] expected: &[&str],
) {
    assert_eq!(
        parts(&json!({"fixed_char_length": parameters}), texts),
        expected
    );
}

#[test]
fn a_text_without_words_has_no_part() {
    assert!(parts(&json!({}), &["", "...", "  "]).is_empty());
}

#[test]
fn a_text_with_too_many_words_is_refused() {
    let chunker = chunker(&json!({"fixed_token_length": {"tokenizer": "letter"}})).unwrap();
    let cut = |text: &str| chunker.cut(text, &mut chunker.limit(1, 2), &mut Vec::new());
    assert!(cut("a b").is_ok());
    let refused = cut("a b c").unwrap_err();
    assert_eq!(refused.kind, ErrorKind::IllegalStateException);
    assert_eq!(
        refused.reason,
        "analyzer letter throws exception: The number of tokens produced by calling _analyze has exceeded the allowed \
         maximum of [2]. This limit can be set by changing the [index.analyze.max_token_count] index level setting."
    );
}

#[rstest]
#[case::several(json!({"delimiter": {}, "fixed_token_length": {}}), "Unable to create text_chunking processor as [algorithm] contains multiple algorithms")]
#[case::unknown(json!({"zz": {}}), "Chunking algorithm [zz] is not supported. Supported chunking algorithms are [fixed_token_length, delimiter, fixed_char_length]")]
#[case::no_object(json!({"delimiter": 1}), "Unable to create text_chunking processor as parameters for [delimiter] algorithm must be an object")]
#[case::empty(json!({"delimiter": {"delimiter": ""}}), "Parameter [delimiter] should not be empty.")]
#[case::no_text(json!({"delimiter": {"delimiter": 1}}), "Parameter [delimiter] must be of java.lang.String type")]
#[case::no_parts(json!({"delimiter": {"max_chunk_limit": 0}}), "Parameter [max_chunk_limit] must be positive or -1 to disable this parameter")]
#[case::negative_parts(json!({"delimiter": {"max_chunk_limit": -2}}), "Parameter [max_chunk_limit] must be positive or -1 to disable this parameter")]
#[case::no_integer(json!({"delimiter": {"max_chunk_limit": 2.5}}), "Parameter [max_chunk_limit] must be of java.lang.Integer type")]
#[case::no_words(json!({"fixed_token_length": {"token_limit": 0}}), "Parameter [token_limit] must be positive.")]
#[case::huge(json!({"fixed_token_length": {"token_limit": 5_000_000_000_i64}}), "Parameter [token_limit] must be of java.lang.Integer type")]
#[case::tokenizer(json!({"fixed_token_length": {"tokenizer": "ngram"}}), "Tokenizer [ngram] is not supported for [fixed_token_length] algorithm. Supported tokenizers are [classic, standard, lowercase, uax_url_email, letter, thai, whitespace]")]
#[case::overlap(json!({"fixed_token_length": {"overlap_rate": 0.6}}), "Parameter [overlap_rate] must be between 0.0 and 0.5")]
#[case::negative_overlap(json!({"fixed_token_length": {"overlap_rate": -0.1}}), "Parameter [overlap_rate] must be between 0.0 and 0.5")]
#[case::no_rate(json!({"fixed_token_length": {"overlap_rate": "x"}}), "Parameter [overlap_rate] must be of java.lang.Double type")]
#[case::no_characters(json!({"fixed_char_length": {"char_limit": 0}}), "Parameter [char_limit] must be positive.")]
#[case::shown_overlap(json!({"fixed_char_length": {"overlap_rate": 0.6}}), "Parameter [overlap_rate] must be between 0.0 and 0.5, but was 0.6")]
fn a_wrong_algorithm_is_refused(#[case] algorithm: Value, #[case] expected: &str) {
    assert_eq!(chunker(&algorithm).unwrap_err(), expected);
}

#[test]
fn numbers_may_be_texts() {
    let algorithm =
        json!({"fixed_char_length": {"char_limit": "4", "overlap_rate": "0.5", "zz": 1}});
    assert_eq!(parts(&algorithm, &["abcdef"]), ["abcd", "cdef"]);
}
