use serde_json::json;

use super::*;

#[test]
fn shards_report_every_shard_successful() {
    assert_eq!(
        shards(2),
        json!({"total": 2, "successful": 2, "skipped": 0, "failed": 0})
    );
}
