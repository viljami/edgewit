//! Which `bool` is one `filter` alone.

use rstest::rstest;

use super::{
    super::query::{Bool, Query},
    is_lone_filter,
};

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
