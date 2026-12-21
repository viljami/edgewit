use serde_json::json;

use super::changes;

#[test]
fn each_setting_shows_its_old_and_new_value() {
    let new = [
        ("search.max_buckets".to_owned(), Some("100".to_owned())),
        ("cluster.routing.allocation.enable".to_owned(), None),
        (
            "plugins.alerting.token".to_owned(),
            Some("test-token".to_owned()),
        ),
    ];
    let current = |setting: &str| match setting {
        "search.max_buckets" => Some("65535".to_owned()),
        "cluster.routing.allocation.enable" => Some("all".to_owned()),
        _ => None,
    };
    assert_eq!(
        changes("persistent", &new, current),
        [
            json!({"setting": "search.max_buckets", "old_value": "65535", "new_value": "100", "scope": "persistent", "operation": "set"}),
            json!({"setting": "cluster.routing.allocation.enable", "old_value": "all", "new_value": null, "scope": "persistent", "operation": "removed"}),
            json!({"setting": "plugins.alerting.token", "old_value": null, "new_value": "***REDACTED***", "scope": "persistent", "operation": "set"}),
        ]
    );
}
