use rstest::rstest;

use super::Version;

#[rstest]
#[case::release(
    "1.0.0",
    "1.0.0",
    "00000000000000000001.00000000000000000000.00000000000000000000~"
)]
#[case::pre_release(
    "1.2.3-Alpha.10",
    "1.2.3-Alpha.10",
    "00000000000000000001.00000000000000000002.00000000000000000003-alpha.10"
)]
#[case::build(
    "1.2.3+b1",
    "1.2.3+b1",
    "00000000000000000001.00000000000000000002.00000000000000000003~"
)]
#[case::both(
    "0.0.0-a-b.0+01.x-y",
    "0.0.0-a-b.0+01.x-y",
    "00000000000000000000.00000000000000000000.00000000000000000000-a-b.0"
)]
#[case::spaces(
    " 1 2  \t 3 ",
    "1.2.3",
    "00000000000000000001.00000000000000000002.00000000000000000003~"
)]
#[case::brackets(
    "[1.2.3]",
    "1.2.3",
    "00000000000000000001.00000000000000000002.00000000000000000003~"
)]
#[case::largest(
    "2147483647.0.10",
    "2147483647.0.10",
    "00000000002147483647.00000000000000000000.00000000000000000010~"
)]
fn a_version_is_shown_and_ordered(#[case] text: &str, #[case] shown: &str, #[case] key: &str) {
    let version = Version::parse(text).unwrap();
    assert_eq!(version.shown(), shown);
    assert_eq!(version.key(), key);
}

#[rstest]
#[case::empty("", "Version string cannot be null or empty")]
#[case::blank(" ", "Invalid semantic version format: []")]
#[case::two_numbers("1.0", "Invalid semantic version format: [1.0]")]
#[case::four_numbers("1.0.0.0", "Invalid semantic version format: [1.0.0.0]")]
#[case::a_letter("v1.0.0", "Invalid semantic version format: [v1.0.0]")]
#[case::a_zero_in_front("01.0.0", "Invalid semantic version format: [01.0.0]")]
#[case::no_pre_release("1.0.0-", "Invalid semantic version format: [1.0.0-]")]
#[case::a_zero_before_a_pre_release("1.0.0-01", "Invalid semantic version format: [1.0.0-01]")]
#[case::an_empty_word("1.0.0-a..b", "Invalid semantic version format: [1.0.0-a..b]")]
#[case::no_build("1.0.0+", "Invalid semantic version format: [1.0.0+]")]
#[case::two_builds("1.0.0+a+b", "Invalid semantic version format: [1.0.0+a+b]")]
#[case::another_letter("1.0.0-é", "Invalid semantic version format: [1.0.0-é]")]
#[case::an_underscore("1.0.0_1", "Invalid semantic version format: [1.0.0_1]")]
#[case::words("a b", "Invalid semantic version format: [a.b]")]
fn a_text_that_is_no_version_is_refused(#[case] text: &str, #[case] why: &str) {
    let error = Version::parse(text).unwrap_err();
    assert_eq!(error.reason, why);
}

#[test]
fn a_number_that_is_too_large_is_refused() {
    let error = Version::parse("1.2147483648.0").unwrap_err();
    assert_eq!(error.reason, "Invalid version numbers in: 1.2147483648.0");
    let cause = error.detail.unwrap().caused_by.unwrap();
    assert_eq!(cause.reason, "For input string: \"2147483648\"");
}
