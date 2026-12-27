use rstest::rstest;

use super::{Sed, Swap};
use crate::analysis::budget::Budget;

#[rstest]
#[case::every_match("s/a/b/", "banana", "bbnbnb")]
#[case::every_match_said("s/a/b/g", "banana", "bbnbnb")]
#[case::whatever_the_case_only_the_first("s/A/b/i", "banana", "bbnana")]
#[case::whatever_the_case_all("s/A/b/gi", "banana", "bbnbnb")]
#[case::the_second("s/a/b/2", "banana", "banbna")]
#[case::all_for_none("s/a/b/0", "banana", "bbnbnb")]
#[case::one_too_many("s/a/b/4", "banana", "banana")]
#[case::groups(r"s/(b)(a)/\2\1/", "banana", "abnana")]
#[case::a_group_of_one_match(r"s/(n)a/<\1>/2", "banana", "bana<n>")]
#[case::a_digit_of_the_text("s/b/x1/", "banana", "x1anana")]
#[case::nothing_instead("s/an//", "banana", "ba")]
#[case::letters("y/ab/xy/", "banana", "yxnxnx")]
#[case::letters_without_another("y/ab/x/", "banana", "xnxnx")]
fn sed_changes_a_text(#[case] pattern: &str, #[case] text: &str, #[case] expected: &str) {
    let sed = Sed::read(pattern).unwrap_or_else(|error| panic!("{error:?}"));

    assert_eq!(sed.apply(text, &mut Budget::default()), expected);
}

#[rstest]
#[case::two_parts("s/a/b", "Failed to optimize sed expression: s/a/b")]
#[case::nothing_to_find("s//b/", "Failed to optimize sed expression: s//b/")]
#[case::an_unknown_flag("s/a/b/x", "Failed to optimize sed expression: s/a/b/x")]
#[case::no_letters("y//b/", "Failed to optimize sed expression: y//b/")]
#[case::another_command("d/a/", "Unsupported sed pattern: d/a/")]
fn bad_expressions_are_refused(#[case] pattern: &str, #[case] details: &str) {
    let refused = Sed::read(pattern)
        .map(|_| ())
        .map_err(|error| error.details);

    assert_eq!(refused, Err(details.to_owned()));
}

#[rstest]
#[case::a_part("an", "AN", "banana", "bANANa")]
#[case::nothing("", "x", "banana", "banana")]
#[case::the_whole_text("b*", "<*>", "banana", "<anana>")]
#[case::not_the_whole_text("a*", "<*>", "banana", "banana")]
#[case::two_parts("*n*", "*-*", "banana", "ba-ana")]
#[case::without_the_parts("*n*", "x", "banana", "x")]
#[case::a_star_itself(r"a\**", "b*", "a*c", "bc")]
#[case::a_star_given("a*", r"\*", "abc", "*")]
fn replace_swaps_texts(
    #[case] from: &str,
    #[case] to: &str,
    #[case] text: &str,
    #[case] expected: &str,
) {
    let swap = Swap::new(from, to).unwrap_or_else(|error| panic!("{error:?}"));

    assert_eq!(swap.apply(text, &mut Budget::default()), expected);
}

#[rstest]
#[case::counts(
    "*a*",
    "*",
    "Error in 'replace' command: Wildcard count mismatch - pattern has 2 wildcard(s), replacement has 1. Replacement must have same number of wildcards or none."
)]
#[case::an_open_escape(
    r"a\",
    "b",
    "Invalid escape sequence: pattern ends with unescaped backslash"
)]
#[case::an_open_escape_instead(
    "a*",
    r"b\",
    "Invalid escape sequence: replacement ends with unescaped backslash"
)]
fn bad_pairs_are_refused(#[case] from: &str, #[case] to: &str, #[case] details: &str) {
    let refused = Swap::new(from, to)
        .map(|_| ())
        .map_err(|error| error.details);

    assert_eq!(refused, Err(details.to_owned()));
}

#[test]
fn a_text_that_would_grow_too_long_stays() {
    let swap = Swap::new("a", &"b".repeat(1 << 20)).unwrap_or_else(|error| panic!("{error:?}"));
    let text = "a".repeat(1 << 20);

    assert_eq!(swap.apply(&text, &mut Budget::default()), text);
}
