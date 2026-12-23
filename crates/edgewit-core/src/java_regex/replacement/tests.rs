//! Java's replacement texts, as `Matcher.appendReplacement` reads them.

use rstest::rstest;

use crate::{analysis::budget::Budget, java_regex::JavaRegex};

#[rstest]
#[case::whole_match("[$0]", "[ab]")]
#[case::groups("$2$1", "ba")]
#[case::named("${last}", "b")]
#[case::only_the_digits_of_a_group_there_is("$12", "a2")]
#[case::escaped(r"\$1\\", r"$1\")]
fn replacements(#[case] with: &str, #[case] expected: &str) {
    let regex = JavaRegex::new("(a)(?<last>b)", "").unwrap();
    let with = regex.replacement(with).unwrap();

    assert_eq!(
        regex.replace("ab", &with, true, &mut Budget::default()),
        expected
    );
}

#[rstest]
#[case::no_such_group("$3")]
#[case::no_such_name("${x}")]
#[case::dollar_alone("a$")]
#[case::backslash_alone("a\\")]
fn wrong_replacements(#[case] with: &str) {
    let regex = JavaRegex::new("(a)(?<last>b)", "").unwrap();

    assert!(regex.replacement(with).is_err());
}
