use serde_json::json;

use super::sizes;

#[test]
fn no_byte_needs_an_upgrade() {
    assert_eq!(
        sizes(2048),
        json!({
            "size_in_bytes": 2048,
            "size_to_upgrade_in_bytes": 0,
            "size_to_upgrade_ancient_in_bytes": 0,
        })
    );
}
