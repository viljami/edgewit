use serde_json::json;

use super::PerNode;
use crate::state::Metadata;

/// Without a limit the metadata reads as an older release wrote it; a limit reaches every node.
#[test]
fn a_limit_is_published_and_the_default_is_not() {
    let published = |limit: i32| {
        let metadata = Metadata {
            per_node: PerNode(limit),
            ..Metadata::default()
        };
        let sent = serde_json::to_value(&metadata).unwrap();
        let read: Metadata = serde_json::from_value(sent.clone()).unwrap();
        assert_eq!(read, metadata);
        sent.get("per_node").cloned()
    };
    assert_eq!(published(-1), None);
    assert_eq!(published(2), Some(json!(2)));
    assert_eq!(published(0), Some(json!(0)));
}
