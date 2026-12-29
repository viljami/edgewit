use rstest::rstest;

use super::{ALL, ANYSTRING, COMPLEMENT, INTERVAL, Regex, parse_flags};

fn matches(pattern: &str, text: &str) -> bool {
    Regex::new(pattern, ALL, false).unwrap().is_match(text)
}

#[rstest]
#[case::literal("fox", "fox", true)]
#[case::whole_term_only("fo", "fox", false)]
#[case::any_char("f.x", "fox", true)]
#[case::star("fo.*", "foxes", true)]
#[case::plus("a+", "", false)]
#[case::optional("colou?r", "color", true)]
#[case::counted("a{2,3}", "aaa", true)]
#[case::too_many("a{2,3}", "aaaa", false)]
#[case::at_least("a{2,}", "aaaaa", true)]
#[case::exactly("a{2}", "aaa", false)]
#[case::union("fox|dog", "dog", true)]
#[case::group("f(o|e)x", "fex", true)]
#[case::empty_group("f()ox", "fox", true)]
#[case::class("[a-c]x", "bx", true)]
#[case::negated_class("[^a-c]x", "bx", false)]
#[case::class_dash_literal("[a-c-e]", "-", true)]
#[case::bracket_in_class("[]a]", "]", true)]
#[case::quoted("\"a.b\"", "a.b", true)]
#[case::quoted_is_literal("\"a.b\"", "axb", false)]
#[case::escaped("a\\.b", "axb", false)]
#[case::digit("item\\d+", "item42", true)]
#[case::digit_in_class("[\\d]+", "42", true)]
#[case::word("\\w+", "a_1", true)]
#[case::space("a\\sb", "a b", true)]
#[case::not_space("a\\Sb", "a b", false)]
#[case::backslash("a\\\\b", "a\\b", true)]
#[case::star_first_is_literal("*a", "*a", true)]
#[case::bar_first_is_literal("|a", "|a", true)]
#[case::anystring("@x", "abcx", true)]
#[case::intersection("fox&.*x", "fox", true)]
#[case::intersection_fails("fox&d.*", "fox", false)]
#[case::leading_ampersand("&x", "&x", true)]
#[case::interval("item<1-50>", "item42", true)]
#[case::interval_out("item<1-50>", "item51", false)]
#[case::interval_zeros("<1-50>", "0042", true)]
#[case::interval_fixed("<05-10>", "7", false)]
#[case::interval_fixed_padded("<05-10>", "07", true)]
#[case::interval_swapped("<50-1>", "42", true)]
#[case::empty_language("fox#", "fox", false)]
#[case::tilde_is_literal("~fox", "~fox", true)]
#[case::empty_pattern("", "", true)]
#[case::unicode("f.x", "fäx", true)]
fn patterns_match_whole_terms(#[case] pattern: &str, #[case] text: &str, #[case] matched: bool) {
    assert_eq!(matches(pattern, text), matched, "{pattern} on {text}");
}

#[test]
fn flags_turn_syntax_on() {
    let without = Regex::new("item<1-50>", ANYSTRING, false).unwrap();
    let complement = Regex::new("~(fox)", COMPLEMENT, false).unwrap();

    assert!(!without.is_match("item42"));
    assert!(without.is_match("item<1-50>"));
    assert!(Regex::new("<1-50>", INTERVAL, false).unwrap().is_match("7"));
    assert!(complement.is_match("dog"));
    assert!(!complement.is_match("fox"));
}

#[test]
fn case_insensitive_folds_characters_but_not_ranges() {
    let folded = |pattern: &str, text: &str| Regex::new(pattern, ALL, true).unwrap().is_match(text);

    assert!(folded("FOX", "fox"));
    assert!(folded("\"FO\"x", "fox"));
    assert!(folded("[X]", "x"));
    assert!(!folded("[A-Z]OX", "fox"));
}

#[rstest]
#[case::open_class("[a", "expected ']' at position 2")]
#[case::empty_class("[]fox", "expected ']' at position 5")]
#[case::open_group("(fox", "expected ')' at position 4")]
#[case::close_group("fox)", "end-of-string expected at position 3")]
#[case::open_quote("\"fo", "expected '\"' at position 3")]
#[case::trailing_escape("fo\\", "unexpected end-of-string")]
#[case::trailing_bar("fox|", "unexpected end-of-string")]
#[case::trailing_ampersand("x&", "unexpected end-of-string")]
#[case::open_count("x{2", "expected '}' at position 3")]
#[case::no_count("x{,3}", "integer expected at position 2")]
#[case::count_order("x{3,2}", "invalid repetition range(out of order): 3..2")]
#[case::range_order("[z-a]", "invalid range: from (122) cannot be > to (97)")]
#[case::open_angle("fo<1-2", "expected '>' at position 6")]
#[case::bad_interval("<1-2-3>", "interval syntax error at position 6")]
#[case::named("<abc>", "'abc' not found")]
#[case::unknown_class("\\q", "invalid character class \\q")]
fn bad_patterns_get_lucenes_errors(#[case] pattern: &str, #[case] reason: &str) {
    assert_eq!(Regex::new(pattern, ALL, false), Err(reason.to_owned()));
}

#[rstest]
#[case::literal("a", 1)]
#[case::concat("ab", 3)]
#[case::union("a|b", 3)]
#[case::counted("a{100}", 101)]
#[case::nested_repeat("(a{200}){200}", 40201)]
fn states_measures_how_large_the_automaton_would_be(#[case] pattern: &str, #[case] states: usize) {
    assert_eq!(Regex::new(pattern, ALL, false).unwrap().states(), states);
}

/// Each step is one more look at the text, so a text of three characters ends this after three.
#[rstest]
#[case::too_short("a{2000000}", "aaa", false)]
#[case::of_nothing("(a?){2000000}", "aaa", true)]
#[case::of_nothing_but_another("(a?){2000000}", "aab", false)]
#[case::nested("((a?){1000000}){1000000}", "aaa", true)]
fn a_huge_repetition_costs_no_more_than_the_text(
    #[case] pattern: &str,
    #[case] text: &str,
    #[case] is_match: bool,
) {
    let regex = Regex::new(pattern, ALL, false).unwrap();
    assert_eq!(regex.is_match(text), is_match);
}

#[test]
fn flags_are_read_as_opensearch_reads_them() {
    assert_eq!(parse_flags(""), Ok(ALL));
    assert_eq!(parse_flags("interval|anystring"), Ok(INTERVAL | ANYSTRING));
    assert_eq!(parse_flags("NONE"), Ok(0));
    assert_eq!(
        parse_flags("BOGUS"),
        Err("Unknown regexp flag [BOGUS]".to_owned())
    );
}
