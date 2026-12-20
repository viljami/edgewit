use rstest::rstest;

use super::{is_stale, same};

#[rstest]
#[case::older(4, 5, true)]
#[case::the_same(5, 5, false)]
#[case::newer(6, 5, false)]
fn only_a_state_older_than_the_applied_one_is_stale(
    #[case] version: u64,
    #[case] synced: u64,
    #[case] stale: bool,
) {
    assert_eq!(is_stale(version, synced), stale);
}

#[rstest]
#[case::equal_text("{\"a\": 1}", "{\"a\": 1}", true)]
#[case::the_same_json_written_another_way("{\n  \"a\": 1\n}", "{\"a\":1}", true)]
#[case::other_json("{\"a\": 1}", "{\"a\": 2}", false)]
#[case::not_json("one", "two", false)]
fn a_metadata_file_is_unchanged_when_it_says_the_same(
    #[case] one: &str,
    #[case] other: &str,
    #[case] expected: bool,
) {
    assert_eq!(same(one, other), expected);
}
