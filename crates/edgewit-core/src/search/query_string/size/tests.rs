use rstest::rstest;

use super::{DEEPEST, DEFAULT, Limits, depth};
use crate::search::query_string::syntax::{Operator, parse};

const SMALL: Limits = Limits {
    length: 9,
    logs_only: false,
    depth: 2,
};

#[rstest]
#[case::none("a b", 0)]
#[case::groups("(a (b) (c (d)))", 3)]
#[case::side_by_side("(a) (b)", 1)]
#[case::between_quotes("\"((a\" (b)", 1)]
#[case::closed_between_quotes("(\")\" (b))", 2)]
#[case::escaped("\\((a)", 2)]
#[case::closed_before_it_opens(")(a", 0)]
fn brackets_are_counted_as_opensearch_counts_them(#[case] text: &str, #[case] expected: usize) {
    assert_eq!(depth(text), expected);
}

#[rstest]
#[case::as_long("abcdefghi", None)]
#[case::longer(
    "abcdefghij",
    Some(
        "Query string length exceeds max allowed length 9 (search.query.max_query_string_length); actual length: 10"
    )
)]
#[case::in_utf_16("ääääääääb", None)]
#[case::a_pair_counts_twice(
    "😀😀😀😀😀",
    Some(
        "Query string length exceeds max allowed length 9 (search.query.max_query_string_length); actual length: 10"
    )
)]
#[case::as_deep("((a))", None)]
#[case::deeper_comes_first(
    "(((a))) and more",
    Some(
        "Query string parenthesis nesting depth exceeds max allowed depth 2 (search.query.max_query_nesting_depth); \
         actual depth: 3"
    )
)]
fn a_long_or_deep_string_is_refused(#[case] text: &str, #[case] refused: Option<&str>) {
    assert_eq!(SMALL.check(text).err().as_deref(), refused);
}

#[test]
fn a_long_string_may_only_be_logged() {
    let limits = Limits {
        logs_only: true,
        ..SMALL
    };
    assert_eq!(limits.check("a much longer one"), Ok(()));
    assert!(limits.check("(((a)))").is_err(), "a deep one is refused");
}

#[test]
fn the_defaults_are_opensearchs() {
    assert!(DEFAULT.check(&"a".repeat(32_000)).is_ok());
    assert!(DEFAULT.check(&"a".repeat(32_001)).is_err());
    let nested = |depth| format!("{}a{}", "(".repeat(depth), ")".repeat(depth));
    assert!(DEFAULT.check(&nested(200)).is_ok());
    assert!(DEFAULT.check(&nested(201)).is_err());
}

/// Quotes hide brackets from the count that the reader sees, so it keeps a limit of its own.
#[test]
fn the_reader_stops_before_its_stack_ends() {
    let hidden = |depth| format!("\\\" {}a{}", "(".repeat(depth), ")".repeat(depth));
    assert_eq!(depth(&hidden(DEEPEST + 1)), 0);
    let read = |text: &str| parse(text, Operator::Or, &|_, _| false);
    assert!(read(&hidden(DEEPEST)).is_ok());
    let refused = read(&hidden(DEEPEST + 1)).unwrap_err();
    assert!(refused.contains("max allowed depth 400"), "{refused}");
}
