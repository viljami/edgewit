use rstest::rstest;

use super::{SEARCH, remote};

#[rstest]
#[case::remote_index(SEARCH, "edge-1:logs", true)]
#[case::remote_pattern(SEARCH, "edge-*:logs-*", true)]
#[case::local_index(SEARCH, "logs", false)]
#[case::date_math_with_a_time_zone(SEARCH, "<logs-{now/d{yyyy.MM.dd|+12:00}}>", false)]
#[case::not_a_search("indices:data/write/index", "edge-1:logs", false)]
fn only_a_searchs_cluster_parts_are_left_to_the_remote(
    #[case] action: &str,
    #[case] part: &str,
    #[case] left: bool,
) {
    assert_eq!(remote(action, part), left);
}
