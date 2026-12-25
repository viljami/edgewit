//! Error names as `_validate/query` shows them.

use rstest::rstest;

use super::java_name;
use crate::error::{ErrorKind, IndexError};

#[rstest]
#[case("query_shard_exception", "QueryShardException")]
#[case("parsing_exception", "ParsingException")]
#[case("x_content_parse_exception", "XContentParseException")]
fn java_names(#[case] kind: &str, #[case] expected: &str) {
    assert_eq!(java_name(kind), expected);
}

fn failed(reason: &str) -> IndexError {
    IndexError::of(ErrorKind::ParsingException, reason)
}

#[rstest]
#[case::alone(failed("no"), "ParsingException[no]")]
#[case::of_opensearch(
    failed("a").with_caused_by(IndexError::parse("b")),
    "ParsingException[a]; nested: OpenSearchParseException[b];; OpenSearchParseException[b]",
)]
#[case::of_java(
    failed("a").with_caused_by(IndexError::of(ErrorKind::IoException, "b")),
    "ParsingException[a]; nested: IOException[b];; java.io.IOException: b",
)]
#[case::without_a_reason(
    failed("a").with_caused_by(IndexError::of(ErrorKind::NullPointerException, "")),
    "ParsingException[a]; nested: NullPointerException;; java.lang.NullPointerException",
)]
#[case::two_causes(
    failed("a").with_caused_by(
        IndexError::parse("b").with_caused_by(IndexError::of(ErrorKind::SyntaxException, "c")),
    ),
    "ParsingException[a]; nested: OpenSearchParseException[b]; nested: ParseException[c];; \
     OpenSearchParseException[b]; nested: ParseException[c];; \
     org.apache.lucene.queryparser.classic.ParseException: c",
)]
fn an_error_tells_its_causes(#[case] error: IndexError, #[case] expected: &str) {
    assert_eq!(error.detailed(), expected);
}

#[test]
fn a_chain_ends_after_12_errors() {
    let chain = (0..20).fold(IndexError::illegal_argument("x"), |cause, _| {
        IndexError::illegal_argument("x").with_caused_by(cause)
    });
    let shown = chain.detailed();
    assert_eq!(shown.matches("nested").count(), 11);
}
