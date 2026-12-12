//! `minimum_should_match` counting.

use rstest::rstest;

use super::minimum_should_match;

#[rstest]
#[case::count("2", 3, 2)]
#[case::negative_count("-1", 3, 2)]
#[case::percent("50%", 3, 1)]
#[case::negative_percent("-25%", 4, 3)]
#[case::more_than_there_are("5", 3, 5)]
#[case::below_none("-5", 3, 0)]
#[case::no_optional_clauses("1", 0, 1)]
fn minimum_should_match_counts_clauses(
    #[case] spec: &str,
    #[case] count: usize,
    #[case] expected: usize,
) {
    assert_eq!(minimum_should_match(spec, count), expected);
}
