use rstest::rstest;

use super::is_pattern;

/// As OpenSearch 3.10.1 takes or refuses them.
#[rstest]
#[case::name("logs-2026.12_a", true)]
#[case::pattern("logs-*", true)]
#[case::hidden(".logs", true)]
#[case::minus("-logs", true)]
#[case::dots("a..b", true)]
#[case::of_a_cluster("west:logs", true)]
#[case::of_clusters("w*:logs", true)]
#[case::of_a_cluster_with_a_digit("1west:logs", true)]
#[case::of_every_cluster("*:logs", true)]
#[case::of_a_cluster_with_a_colon("a:b:c", true)]
#[case::empty("", false)]
#[case::upper_case("Logs", false)]
#[case::space("a b", false)]
#[case::plus("+a", false)]
#[case::question_mark("a?", false)]
#[case::no_index("west:", false)]
#[case::no_cluster(":logs", false)]
#[case::cluster_in_upper_case("West:logs", false)]
#[case::cluster_with_an_underscore("_west:logs", false)]
#[case::cluster_with_a_dot("a.b:logs", false)]
#[case::two_colons("a:b:c:logs", false)]
fn a_name_is_one_that_an_index_can_have(#[case] name: &str, #[case] expected: bool) {
    assert_eq!(is_pattern(name), expected);
}

#[test]
fn a_name_has_at_most_255_signs() {
    assert!(is_pattern(&"a".repeat(255)));
    assert!(!is_pattern(&"a".repeat(256)));
    assert!(is_pattern(&format!("{}:a", "a".repeat(255))));
    assert!(!is_pattern(&format!("{}:a", "a".repeat(256))));
}
