use rstest::rstest;

use super::*;

#[rstest]
#[case::whole("root", "root", true)]
#[case::other_case("root", "Root", false)]
#[case::longer("root", "roots", false)]
#[case::empty("", "", true)]
#[case::empty_is_not_any("", "x", false)]
#[case::start("ro*", "root", true)]
#[case::not_start("ro*", "aroot", false)]
#[case::end("*ot", "root", true)]
#[case::not_end("*ot", "rota", false)]
#[case::inside("*oo*", "root", true)]
#[case::not_inside("*ox*", "root", false)]
#[case::one("r??t", "root", true)]
#[case::one_of_many_bytes("r?t", "r€t", true)]
#[case::one_missing("root?", "root", false)]
#[case::between("a*b*c", "a-b-b-c", true)]
#[case::between_again("*ab*abc", "ab-ababc", true)]
#[case::between_missing("a*b*c", "a-c-b", false)]
#[case::between_and_more("a*b*c", "a-b-c-d", false)]
#[case::one_and_more("r?t", "rota", false)]
#[case::any("*", "", true)]
#[case::escaped_star(r"a\*", "a*", true)]
#[case::escaped_star_is_no_wildcard(r"a\*", "ab", false)]
#[case::escaped_backslash(r"a\\*", r"a\b", true)]
#[case::path(r"C:\Windows\cmd.exe", r"C:\Windows\cmd.exe", true)]
#[case::last_backslash(r"C:\", r"C:\", true)]
fn matches(#[case] pattern: &str, #[case] text: &str, #[case] expected: bool) {
    assert_eq!(Pattern::parse(pattern).matches(text), expected);
}

// What OpenSearch 3.10.1 shows.
#[rstest]
#[case::spaces("Hello Big World", r#""Hello_ws_Big_ws_World""#)]
#[case::wildcards("r??t*", "r??t*")]
#[case::escaped(r"/bin/a-b\*", r#""\/bin\/a\-b\*""#)]
#[case::empty("", r#""""#)]
fn query(#[case] pattern: &str, #[case] expected: &str) {
    assert_eq!(Pattern::parse(pattern).query(), expected);
}

#[test]
fn a_star_is_added_once() {
    let pattern = Pattern::parse("*a*").after_anything().before_anything();
    assert_eq!(pattern, Pattern::parse("*a*"));
    let pattern = Pattern::parse("a").after_anything().before_anything();
    assert_eq!(pattern, Pattern::parse("*a*"));
}
