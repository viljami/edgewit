//! Which 429s mean that a node wrote nothing.

use rstest::rstest;
use serde_json::json;

use super::refused;

#[rstest]
#[case::too_many_writes(429, "rejected_execution_exception", true)]
#[case::a_block(429, "cluster_block_exception", false)]
#[case::another_status(503, "rejected_execution_exception", false)]
fn only_the_refusal_of_a_full_node_is_sent_again(
    #[case] status: u16,
    #[case] kind: &str,
    #[case] again: bool,
) {
    let item = json!({"index": {"_index": "i", "_id": "1", "status": status, "error": {"type": kind, "reason": "r"}}});
    assert_eq!(refused(&item), again);
}

#[test]
fn a_written_item_is_not_sent_again() {
    assert!(!refused(&json!({"index": {"_id": "1", "status": 201}})));
}
