//! How many clauses must match, as OpenSearch 3.10.1 counts them.

use rstest::rstest;

use super::{minimum_should_match, parse};
use crate::error::ErrorKind;

#[rstest]
#[case::count("2", 3, 2)]
#[case::with_a_sign("+2", 3, 2)]
#[case::among_blanks(" 2 ", 3, 2)]
#[case::negative_count("-1", 3, 2)]
#[case::percent("50%", 3, 1)]
#[case::negative_percent("-25%", 4, 3)]
#[case::negative_percent_of_less_than_one("-25%", 3, 3)]
#[case::percent_of_many("29%", 100, 29)]
#[case::more_than_there_are("5", 3, 5)]
#[case::below_none("-5", 3, 0)]
#[case::no_optional_clauses("1", 0, 1)]
#[case::up_to_a_condition("2<70%", 2, 2)]
#[case::over_a_condition("2<70%", 3, 2)]
#[case::between_conditions("2<-25% 9<-3", 8, 6)]
#[case::over_every_condition("2<-25% 9<-3", 10, 7)]
#[case::blanks_in_a_condition("2 < 1", 3, 1)]
#[case::only_the_first_number("1<2<3", 3, 2)]
#[case::what_is_not_reached("3<x", 3, 3)]
fn clauses_that_must_match(#[case] spec: &str, #[case] count: usize, #[case] least: usize) {
    assert_eq!(parse(spec, count), Ok(least));
}

#[rstest]
#[case::a_word("x", "For input string: \"x\"")]
#[case::nothing("", "For input string: \"\"")]
#[case::a_fraction("1.5", "For input string: \"1.5\"")]
#[case::a_blank_before_the_percent("50 %", "For input string: \"50 \"")]
#[case::percent_that_is_not_last("5%0", "For input string: \"5%\"")]
#[case::a_condition_without_a_number("<2", "For input string: \"\"")]
#[case::a_condition_without_an_end("1<", "Index 1 out of bounds for length 1")]
#[case::two_blanks_between_conditions("1<1  2<2", "For input string: \"\"")]
fn what_cannot_be_read(#[case] spec: &str, #[case] why: &str) {
    let refused = parse(spec, 3).unwrap_err();
    assert_eq!(refused.reason, why);
    let is_out_of_bounds = refused.kind == ErrorKind::ArrayIndexOutOfBoundsException;
    assert_eq!(is_out_of_bounds, why.starts_with("Index"));
    assert_eq!(minimum_should_match(spec, 3), 0);
}
