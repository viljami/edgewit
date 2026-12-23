use rstest::rstest;

use super::check;

#[rstest]
#[case::equal("tv, television set")]
#[case::replaced("tv, telly => television")]
#[case::escaped(r"a\,b, c\=>d => e")]
#[case::hash_inside("c#, csharp")]
#[case::wordnet("s(100000001,1,'fast',a,1,0).")]
#[case::one_word("tv")]
fn a_rule(#[case] text: &str) {
    assert_eq!(check(text), Ok(()));
}

#[rstest]
#[case::empty("", "is no synonym rule: it is empty")]
#[case::two_lines(
    "a, b\nc, d",
    "is more than one synonym rule: give each line an id of its own"
)]
#[case::two_mac_lines(
    "a, b\rc, d",
    "is more than one synonym rule: give each line an id of its own"
)]
#[case::comment(
    "# tv, television",
    "is no synonym rule: a line that starts with [#] is a comment"
)]
#[case::two_arrows("a => b => c", "is no synonym rule: it has more than one [=>]")]
#[case::nothing_after_an_arrow("a =>", "is no synonym rule: it has nothing between two separators")]
#[case::nothing_after_a_comma(
    "a, b, ",
    "is no synonym rule: it has nothing between two separators"
)]
fn no_rule(#[case] text: &str, #[case] why: &str) {
    assert_eq!(check(text), Err(why));
}
