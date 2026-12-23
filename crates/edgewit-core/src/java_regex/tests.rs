//! Java's regular expressions against what OpenSearch 3.10.1's `pattern_replace` filter does with them.

use rstest::rstest;

use super::JavaRegex;
use crate::analysis::budget::Budget;

fn replaced(pattern: &str, flags: &str, with: &str, text: &str) -> String {
    let regex = JavaRegex::new(pattern, flags).unwrap();
    let with = regex.replacement(with).unwrap();
    regex.replace(text, &with, true, &mut Budget::default())
}

#[rstest]
#[case::end_before_a_last_line_end("b$", "", "b\n", "<>\n")]
#[case::end_before_a_last_crlf("b$", "", "b\r\n", "<>\r\n")]
#[case::absolute_end(r"b\z", "", "b\n", "b\n")]
#[case::dot_is_not_a_line_end("a.b", "", "a\rb", "a\rb")]
#[case::dot_with_dotall("a.b", "DOTALL", "a\nb", "<>")]
#[case::lines("^b", "MULTILINE", "a\nb", "a\n<>")]
#[case::unix_lines("a.b", "UNIX_LINES", "a\rb", "<>")]
#[case::ignoring_case("b", "CASE_INSENSITIVE", "aB", "a<>")]
#[case::comments("a b # c", "COMMENTS", "ab", "<>")]
#[case::literal("a.b", "LITERAL", "axb a.b", "axb <>")]
#[case::two_flags("^b", "MULTILINE|CASE_INSENSITIVE", "a\nB", "a\n<>")]
#[case::ascii_digits(r"\d", "", "1١", "<>١")]
fn patterns(
    #[case] pattern: &str,
    #[case] flags: &str,
    #[case] text: &str,
    #[case] expected: &str,
) {
    assert_eq!(replaced(pattern, flags, "<>", text), expected);
}

#[rstest]
#[case::whole_text("run", "run", true)]
#[case::a_part("run", "runs", false)]
#[case::a_later_alternative("a|ab", "ab", true)]
#[case::an_alternative_that_starts_it("a|ab", "abc", false)]
fn whole_texts(#[case] pattern: &str, #[case] text: &str, #[case] expected: bool) {
    assert_eq!(JavaRegex::whole(pattern).unwrap().matches(text), expected);
}

#[test]
fn an_unknown_flag_is_refused() {
    let error = JavaRegex::new("a", "ZZ").unwrap_err();

    assert_eq!(error.reason, "Unknown regex flag [ZZ]");
}
