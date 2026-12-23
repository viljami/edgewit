use rstest::rstest;

use super::*;

const NAMES: [&str; 4] = ["mode", "missing", "nested", "nested_path"];

#[rstest]
#[case::one("modes", " did you mean [mode]?")]
#[case::the_nearest_first("nested_pat", " did you mean any of [nested_path, nested]?")]
#[case::half_is_too_far("moxx", "")]
#[case::none("type", "")]
#[case::a_swap_is_two_edits("moed", "")]
#[case::empty("", "")]
fn names_spelled_alike_are_suggested(#[case] unknown: &str, #[case] expected: &str) {
    assert_eq!(did_you_mean(unknown, &NAMES), expected);
}

#[test]
fn equally_near_names_come_in_order() {
    assert_eq!(
        did_you_mean("abcx", &["abcz", "abca"]),
        " did you mean any of [abca, abcz]?"
    );
}
