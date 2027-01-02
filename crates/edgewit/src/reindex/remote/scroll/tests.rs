use rstest::rstest;

use super::*;

/// The pauses of OpenSearch's `BackoffPolicy.exponentialBackoff`, which the first of them comes before.
#[rstest]
#[case(0, 500)]
#[case(1, 510)]
#[case(2, 530)]
#[case(5, 1030)]
fn each_pause_is_longer(#[case] tried: u32, #[case] millis: u64) {
    let pause = pause(Duration::from_millis(500), tried);
    assert_eq!(pause, Duration::from_millis(millis));
}

#[rstest]
#[case::opensearch(json!({"distribution": "opensearch", "number": "1.0.0"}), true)]
#[case::elasticsearch_6(json!({"number": "6.8.23"}), false)]
#[case::elasticsearch_7(json!({"number": "7.0.0"}), true)]
#[case::elasticsearch_8(json!({"number": "8.1.0"}), true)]
#[case::no_number(json!({"number": "x"}), false)]
fn an_old_remote_is_refused(#[case] version: Value, #[case] is_read: bool) {
    let root = json!({"version": version}).to_string();
    assert_eq!(check_version(root.as_bytes()).is_ok(), is_read);
}
