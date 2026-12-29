use rstest::rstest;

use super::{super::ALL, MAX_DETERMINIZED_STATES, Regex, Rules};

#[rstest]
#[case::none(0, MAX_DETERMINIZED_STATES)]
#[case::fewer(9_999, MAX_DETERMINIZED_STATES)]
#[case::more(10_001, 10_001)]
#[case::most(1_000_000, 1_000_000)]
fn a_query_may_ask_for_more_states(#[case] states: i32, #[case] most: usize) {
    let mut rules = Rules::default();
    rules.allow("regexp", states).unwrap();
    assert_eq!((rules.most_states, rules.flags), (most, ALL));
}

#[rstest]
#[case::negative(
    -1,
    "[regexp] max_determinized_states cannot be negative but was [-1]"
)]
#[case::past_the_ceiling(
    1_000_001,
    "[regexp] max_determinized_states cannot exceed [1000000] but was [1000001]"
)]
fn numbers_outside_the_range_are_refused(#[case] states: i32, #[case] reason: &str) {
    let error = Rules::default().allow("regexp", states).unwrap_err();
    assert_eq!(error.reason, reason);
}

/// `a{n}` implies `n + 1` states.
#[test]
fn an_expression_may_be_as_large_as_allowed() {
    let regex = |n: usize| Regex::new(&format!("a{{{n}}}"), ALL, false).unwrap();
    let mut rules = Rules::default();
    assert_eq!(rules.check(&regex(9_999)), Ok(()));
    let reason = "Determinizing automaton would require more than 10000 states.";
    assert_eq!(rules.check(&regex(10_000)), Err(reason.to_owned()));
    rules.allow("regexp", 10_001).unwrap();
    assert_eq!(rules.check(&regex(10_000)), Ok(()));
}
