//! `minimum_should_match` counting, and which `bool` is one `filter` alone.

use rstest::rstest;

use super::{
    super::query::{Bool, Query},
    is_lone_filter, minimum_should_match,
};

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

#[rstest]
#[case::one(1, 0, 0, 0, true)]
#[case::none(0, 0, 0, 0, false)]
#[case::two(2, 0, 0, 0, false)]
#[case::beside_a_must(1, 1, 0, 0, false)]
#[case::beside_a_should(1, 0, 1, 0, false)]
#[case::beside_a_must_not(1, 0, 0, 1, false)]
#[case::one_must(0, 1, 0, 0, false)]
fn one_filter_and_nothing_else_is_a_lone_filter(
    #[case] filter: usize,
    #[case] must: usize,
    #[case] should: usize,
    #[case] must_not: usize,
    #[case] expected: bool,
) {
    let clauses = |count| vec![Query::Bool(Bool::default()); count];
    let query = Bool {
        filter: clauses(filter),
        must: clauses(must),
        should: clauses(should),
        must_not: clauses(must_not),
        ..Bool::default()
    };
    assert_eq!(is_lone_filter(&query), expected);
}
