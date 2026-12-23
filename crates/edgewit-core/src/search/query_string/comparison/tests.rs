use rstest::rstest;

use super::*;

#[rstest]
#[case::above(">5", Some("5"), None, (false, true))]
#[case::at_least(">=5", Some("5"), None, (true, true))]
#[case::below("<5 6", None, Some("5 6"), (true, false))]
#[case::at_most("<=5", None, Some("5"), (true, true))]
#[case::no_bound_after_equals(">=", Some("="), None, (false, true))]
fn a_range_with_one_bound(
    #[case] text: &str,
    #[case] above: Option<&str>,
    #[case] below: Option<&str>,
    #[case] (include_lower, include_upper): (bool, bool),
) {
    let expected = Node::Range {
        field: None,
        lower: above.map(str::to_owned),
        upper: below.map(str::to_owned),
        include_lower,
        include_upper,
        boost: None,
    };
    assert_eq!(range(text), Some(expected));
}

#[rstest]
#[case::nothing_follows(">")]
#[case::elsewhere("a>5")]
#[case::equals("=5")]
fn other_text(#[case] text: &str) {
    assert_eq!(range(text), None);
}
