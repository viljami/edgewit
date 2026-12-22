use rstest::rstest;

use super::*;

#[rstest]
#[case::the_node_was_not_reached(503, "connection refused", true)]
#[case::the_node_is_not_ready(503, "", true)]
#[case::the_node_does_not_hold_the_shard(
    503,
    r#"{"error":{"type":"unavailable_shards_exception"},"status":503}"#,
    true
)]
#[case::the_search_itself_failed(
    503,
    r#"{"error":{"type":"search_phase_execution_exception"},"status":503}"#,
    false
)]
#[case::the_search_is_wrong(400, r#"{"error":{"type":"parsing_exception"},"status":400}"#, false)]
#[case::the_node_broke(500, "a shard search panicked", false)]
fn another_copy_is_asked_only_when_the_node_is_not_the_one(
    #[case] status: u16,
    #[case] body: &str,
    #[case] elsewhere: bool,
) {
    assert_eq!(is_elsewhere(&failed(status, body.to_owned())), elsewhere);
}
