use rstest::rstest;

use super::*;
use crate::search::lucene_regex::Rules;

fn pattern(kind: Kind, value: &str, case_insensitive: bool) -> Matcher {
    Matcher::new(&TermPattern {
        kind,
        field: "f".to_owned(),
        value: value.to_owned(),
        case_insensitive,
        rewrite: None,
        boost: 1.0,
    })
    .unwrap()
}

#[rstest]
#[case::prefix(Kind::Prefix, "qu", false, "quick", true)]
#[case::prefix_is_whole(Kind::Prefix, "quick", false, "quick", true)]
#[case::prefix_case(Kind::Prefix, "QU", false, "quick", false)]
#[case::prefix_any_case(Kind::Prefix, "QU", true, "quick", true)]
#[case::empty_prefix(Kind::Prefix, "", false, "x", true)]
#[case::term(Kind::Term, "q*", false, "q*", true)]
#[case::term_is_whole(Kind::Term, "q", true, "Quick", false)]
#[case::term_case(Kind::Term, "Q*", false, "q*", false)]
#[case::term_any_case(Kind::Term, "QuIcK é", true, "qUiCk é", true)]
#[case::term_any_case_is_ascii(Kind::Term, "É", true, "é", false)]
#[case::one_char(Kind::Wildcard, "f?x", false, "fox", true)]
#[case::one_char_needs_one(Kind::Wildcard, "f?x", false, "fx", false)]
#[case::any_run(Kind::Wildcard, "*o*", false, "dog", true)]
#[case::any_run_empty(Kind::Wildcard, "dog*", false, "dog", true)]
#[case::escaped(Kind::Wildcard, "f\\*", false, "f*", true)]
#[case::escaped_is_literal(Kind::Wildcard, "f\\*", false, "fox", false)]
#[case::escaped_has_its_case(Kind::Wildcard, "F\\OX", true, "fOx", true)]
#[case::escaped_has_no_other_case(Kind::Wildcard, "F\\OX", true, "fox", false)]
#[case::escaped_after_any_run(Kind::Wildcard, "*\\O", true, "ooO", true)]
#[case::whole_value(Kind::Wildcard, "o", false, "dog", false)]
#[case::unicode(Kind::Wildcard, "caf?", true, "CAFÉ", true)]
#[case::any_case_is_ascii(Kind::Prefix, "É", true, "é", false)]
#[case::regexp(Kind::Regexp(Rules::default()), "f[aeiou]x", false, "fox", true)]
#[case::regexp_whole_term(Kind::Regexp(Rules::default()), "f[aeiou]", false, "fox", false)]
#[case::regexp_any_case(Kind::Regexp(Rules::default()), "FOX", true, "fox", true)]
fn patterns_match_terms(
    #[case] kind: Kind,
    #[case] value: &str,
    #[case] case_insensitive: bool,
    #[case] text: &str,
    #[case] expected: bool,
) {
    assert_eq!(
        pattern(kind, value, case_insensitive).matches(text),
        expected
    );
}

#[rstest]
#[case::prefix(Kind::Prefix, "qu", false, "qu")]
#[case::wildcard(Kind::Wildcard, "fo?x*", false, "fo")]
#[case::escaped(Kind::Wildcard, "f\\*x*", false, "f*x")]
#[case::any_case(Kind::Wildcard, "fox", true, "")]
#[case::regexp(Kind::Regexp(Rules::default()), "fox.*", false, "")]
fn scans_start_at_the_literal_prefix(
    #[case] kind: Kind,
    #[case] value: &str,
    #[case] case_insensitive: bool,
    #[case] prefix: &str,
) {
    assert_eq!(
        pattern(kind, value, case_insensitive).first(),
        prefix.as_bytes()
    );
}

#[rstest]
#[case::suffix("*.gif HTTP/1.0", "GET /images/a.gif HTTP/1.0", true)]
#[case::suffix_miss("*.gif HTTP/1.0", "GET /images/a.gif HTTP/1.1", false)]
#[case::backtracks("*ab*abc", "xabyababc", true)]
#[case::backtracks_miss("*ab*abc", "xabyababd", false)]
#[case::stars_only("**", "", true)]
#[case::one_after_star("*?", "", false)]
#[case::multibyte("*é?", "caféx", true)]
fn wildcards_back_up_to_the_last_star(
    #[case] value: &str,
    #[case] text: &str,
    #[case] expected: bool,
) {
    assert_eq!(
        pattern(Kind::Wildcard, value, false).matches(text),
        expected
    );
}

#[rstest]
#[case::suffix("*.gif HTTP/1.0", Some(Shape::Suffix))]
#[case::contains("*images*", Some(Shape::Contains))]
#[case::exact("GET /", Some(Shape::Exact))]
#[case::stars("**", Some(Shape::Contains))]
#[case::glob("*.gif?", None)]
#[case::middle("GET*gif", None)]
fn simple_patterns_compare_bytes(#[case] value: &str, #[case] expected: Option<Shape>) {
    let matcher = pattern(Kind::Wildcard, value, false);
    let shape = match &matcher.test {
        Test::Literal(shape, _) => Some(*shape),
        _ => None,
    };
    assert_eq!(shape, expected);
    let pieces = glob(value, false);
    for text in [
        "GET /images/a.gif HTTP/1.0",
        "GET /",
        "x.gif",
        "",
        "GET /english/gif",
    ] {
        assert_eq!(
            matcher.matches_bytes(text.as_bytes()),
            walk(&pieces, false, text),
            "{value} on {text}"
        );
    }
}

#[rstest]
#[case::lowest("b", true, false)]
#[case::inside("bat", true, false)]
#[case::before("a", false, false)]
#[case::highest("cat", false, false)]
#[case::beyond("cats", false, true)]
fn ranges_end_after_their_upper_bound(
    #[case] term: &str,
    #[case] matches: bool,
    #[case] is_past: bool,
) {
    let range = Matcher::between(
        Bound::Included("b".to_owned()),
        Bound::Excluded("cat".to_owned()),
    );
    assert_eq!(range.first(), b"b");
    assert_eq!(range.matches(term), matches);
    assert_eq!(range.is_past(term.as_bytes()), is_past);
}
