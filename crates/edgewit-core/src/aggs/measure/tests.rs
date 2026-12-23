use rstest::rstest;

use super::*;

#[rstest]
#[case::name("x", ("x", None))]
#[case::point("x.max", ("x", Some("max")))]
#[case::brackets("x[99.9]", ("x", Some("99.9")))]
#[case::last_point("x.99.9", ("x.99", Some("9")))]
#[case::open_bracket("x[max", ("x[max", None))]
fn a_step_names_an_aggregation_and_a_value(
    #[case] step: &str,
    #[case] expected: (&str, Option<&str>),
) {
    assert_eq!(parts(step), expected);
}
