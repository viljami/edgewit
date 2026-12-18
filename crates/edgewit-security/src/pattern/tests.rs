//! Pattern matching as OpenSearch's `WildcardMatcher` does it.

use rstest::rstest;

use super::{Pattern, Patterns};

#[rstest]
#[case::exact("logs", "logs", true)]
#[case::exact_other("logs", "logs-1", false)]
#[case::star_suffix("logs-*", "logs-2026.12", true)]
#[case::star_matches_empty("logs-*", "logs-", true)]
#[case::star_not_prefix("logs-*", "applogs-1", false)]
#[case::star_middle("logs-*-eu", "logs-2026-eu", true)]
#[case::question_one_char("logs-?", "logs-1", true)]
#[case::question_not_two("logs-?", "logs-12", false)]
#[case::star_alone("*", "anything", true)]
#[case::backtracking("a*b*c", "aXbYbZc", true)]
#[case::backtracking_fails("a*b*c", "aXbYbZ", false)]
#[case::regex_whole_name("/logs-\\d+/", "logs-42", true)]
#[case::regex_not_partial("/logs-\\d+/", "logs-42x", false)]
#[case::bad_regex_matches_itself_only("/[/", "x", false)]
#[case::case_sensitive("Logs", "logs", false)]
#[case::action("indices:data/read*", "indices:data/read/search", true)]
fn a_pattern_matches_names(#[case] pattern: &str, #[case] name: &str, #[case] matches: bool) {
    assert_eq!(Pattern::new(pattern).matches(name), matches);
}

#[rstest]
#[case::star_covers_all("logs-2026*", "*", true)]
#[case::wider_wildcard("logs-2026*", "logs-*", true)]
#[case::narrower_is_not("logs-*", "logs-2026*", false)]
#[case::exact_by_pattern("logs-1", "logs-*", true)]
#[case::other_prefix("metrics-*", "logs-*", false)]
#[case::regex_only_by_star("/logs-.*/", "logs-*", false)]
fn a_requested_pattern_is_covered_by_a_wider_one(
    #[case] requested: &str,
    #[case] granted: &str,
    #[case] covered: bool,
) {
    assert_eq!(
        Pattern::new(requested).is_covered_by(&Pattern::new(granted)),
        covered
    );
}

#[test]
fn a_list_matches_what_any_pattern_matches() {
    let patterns = Patterns::new(["logs-*", "metrics"]);

    assert!(patterns.matches("logs-1"));
    assert!(patterns.matches("metrics"));
    assert!(!patterns.matches("metrics-1"));
    assert!(!Patterns::default().matches("logs-1"));
}
