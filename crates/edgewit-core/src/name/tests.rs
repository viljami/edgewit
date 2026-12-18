//! OpenSearch's index name rules, each with its exact message.

use rstest::rstest;

use super::{is_plain_dir, validate};
use crate::error::ErrorKind;

const CHARS: &str = r#"must not contain the following characters [ , ", *, \, <, |, ,, >, /, ?]"#;

#[rstest]
#[case::uppercase("Logs", "must be lowercase")]
#[case::underscore("_x", "must not start with '_', '-', or '+'")]
#[case::dash("-x", "must not start with '_', '-', or '+'")]
#[case::plus("+x", "must not start with '_', '-', or '+'")]
#[case::comma("a,b", CHARS)]
#[case::star("a*", CHARS)]
#[case::question("a?b", CHARS)]
#[case::quote("a\"b", CHARS)]
#[case::less("a<b", CHARS)]
#[case::greater("a>b", CHARS)]
#[case::pipe("a|b", CHARS)]
#[case::backslash("a\\b", CHARS)]
#[case::slash("a/b", CHARS)]
#[case::space("a b", CHARS)]
#[case::hash("a#b", "must not contain '#'")]
#[case::colon("a:b", "must not contain ':'")]
#[case::dot(".", "must not be '.' or '..'")]
#[case::dot_dot("..", "must not be '.' or '..'")]
#[case::chars_before_start("_a b", CHARS)]
fn refused(#[case] name: &str, #[case] why: &str) {
    let err = validate(name).expect_err("invalid name");
    assert_eq!(err.kind, ErrorKind::InvalidIndexNameException);
    assert_eq!(err.reason, format!("Invalid index name [{name}], {why}"));
    assert_eq!(err.index.as_deref(), Some(name));
}

#[rstest]
#[case::ascii(&"a".repeat(256))]
#[case::multi_byte(&"é".repeat(128))]
fn too_long_counts_bytes(#[case] name: &str) {
    let err = validate(name).expect_err("too long");
    assert!(
        err.reason.ends_with("index name is too long, (256 > 255)"),
        "{}",
        err.reason
    );
}

#[rstest]
#[case::max_ascii(&"a".repeat(255))]
#[case::max_multi_byte(&format!("{}a", "é".repeat(127)))]
#[case::punctuation("a-b_c.d")]
#[case::plus_inside("a+b")]
#[case::leading_digit("1x")]
#[case::dot_prefix(".hidden")]
fn accepted(#[case] name: &str) {
    assert_eq!(validate(name), Ok(()));
}

#[rstest]
#[case::uuid("AaKI6jHoRxXIeHa6LVK7", true)]
#[case::index("logs-2026.12", true)]
#[case::empty("", false)]
#[case::dot(".", false)]
#[case::parent("..", false)]
#[case::absolute("/", false)]
#[case::climbs("../../etc", false)]
#[case::nested("a/b", false)]
#[case::backslash("a\\b", false)]
fn only_plain_directory_names_pass(#[case] name: &str, #[case] plain: bool) {
    assert_eq!(is_plain_dir(name), plain);
}
