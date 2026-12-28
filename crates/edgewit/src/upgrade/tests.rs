use serde_json::json;

use super::sizes;

#[test]
fn no_byte_needs_an_upgrade() {
    let plain = json!({
        "size_in_bytes": 2048,
        "size_to_upgrade_in_bytes": 0,
        "size_to_upgrade_ancient_in_bytes": 0,
    });
    let mut human = plain.clone();
    human["size"] = "2kb".into();
    human["size_to_upgrade"] = "0b".into();
    human["size_to_upgrade_ancient"] = "0b".into();

    assert_eq!(sizes(2048, false), plain);
    assert_eq!(sizes(2048, true), human);
}
