//! Error names as `_validate/query` shows them.

use rstest::rstest;

use super::java_name;

#[rstest]
#[case("query_shard_exception", "QueryShardException")]
#[case("parsing_exception", "ParsingException")]
#[case("x_content_parse_exception", "XContentParseException")]
fn java_names(#[case] kind: &str, #[case] expected: &str) {
    assert_eq!(java_name(kind), expected);
}
