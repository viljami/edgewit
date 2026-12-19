use rstest::rstest;

use super::is_stale;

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
