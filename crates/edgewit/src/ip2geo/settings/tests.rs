use std::time::Duration;

use rstest::rstest;
use serde_json::{Value, json};

use super::{CACHE, DENIED, INTERVAL, check, denied, number, patience};
use crate::cluster_settings::Store;

#[rstest]
#[case::list(json!(["10.0.0.0/8", "::1"]), json!(["10.0.0.0/8", "::1"]))]
#[case::text(json!("10.0.0.0/8, 192.0.2.1"), json!(["10.0.0.0/8", "192.0.2.1"]))]
#[case::nothing(json!([]), json!([]))]
fn networks_are_kept_as_a_list(#[case] value: Value, #[case] kept: Value) {
    assert_eq!(check(DENIED, &value).unwrap(), kept);
}

#[test]
fn what_is_no_network_is_refused() {
    let refused = check(DENIED, &json!(["10.0.0.0/8", "example.com"])).unwrap_err();
    let why =
        format!("Failed to parse value [example.com] for setting [{DENIED}]: it is no network");
    assert_eq!(refused.reason(), why);
}

#[test]
fn the_defaults_are_those_of_opensearch() {
    let settings = Store::default();
    let networks = denied(&settings);
    assert_eq!(networks.len(), 22);
    assert!(networks.contains(&"127.0.0.0/8".to_owned()));
    assert_eq!(check(DENIED, &json!(networks)).unwrap(), json!(networks));
    assert_eq!(patience(&settings), Duration::from_secs(30));
    assert_eq!(
        (number(&settings, INTERVAL), number(&settings, CACHE)),
        (3, 1000)
    );
}
