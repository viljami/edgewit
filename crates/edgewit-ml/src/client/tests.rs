use rstest::rstest;
use serde_json::json;

use super::*;

#[test]
fn what_is_left_out_has_a_default() {
    let config = ClientConfig::read(&json!({"max_connection": 5, "zz": 1})).unwrap();
    let expected = json!({"max_connection": 5, "connection_timeout": 30, "read_timeout": 30,
        "retry_backoff_millis": 200, "retry_timeout_seconds": 30, "max_retry_times": 0,
        "retry_backoff_policy": "constant", "skip_ssl_verification": false, "mutual_tls_enabled": false});
    assert_eq!(json!(config), expected);
}

#[test]
fn everything_can_be_set() {
    let wanted = json!({"max_connection": 1, "connection_timeout": 2, "read_timeout": 3, "retry_backoff_millis": 4,
        "retry_timeout_seconds": 5, "max_retry_times": -1, "retry_backoff_policy": "exponential_full_jitter",
        "skip_ssl_verification": false, "mutual_tls_enabled": false});
    assert_eq!(json!(ClientConfig::read(&wanted).unwrap()), wanted);
}

#[rstest]
#[case::policy(
    json!({"retry_backoff_policy": "zork"}),
    "Unsupported retry backoff policy [zork]. Please use one of [constant, exponential_equal_jitter, \
     exponential_full_jitter]"
)]
#[case::number(json!({"read_timeout": -1}), "[read_timeout] must be a whole number, not [-1]")]
#[case::trust(json!({"skip_ssl_verification": true}), "[skip_ssl_verification] is not supported by Edgewit")]
fn what_cannot_be_used_is_refused(#[case] config: Value, #[case] reason: &str) {
    assert_eq!(ClientConfig::read(&config), Err(Refusal::bad(reason)));
}

#[rstest]
#[case::constant("constant", 3, 7, Some(200))]
#[case::equal("exponential_equal_jitter", 1, 1007, Some(202))]
#[case::equal_least("exponential_equal_jitter", 1, 0, Some(200))]
#[case::full("exponential_full_jitter", 2, 803, Some(2))]
#[case::full_most("exponential_full_jitter", 2, 800, Some(800))]
#[case::no_longer_than_the_limit("exponential_full_jitter", 40, 30_000, Some(30_000))]
#[case::no_more("constant", 41, 0, None)]
fn retries_wait_as_the_policy_says(
    #[case] policy: &str,
    #[case] tried: u32,
    #[case] random: u64,
    #[case] expected: Option<u64>,
) {
    let config = ClientConfig {
        max_retry_times: 41,
        retry_backoff_policy: policy.to_owned(),
        ..ClientConfig::default()
    };
    assert_eq!(config.wait(tried, random), expected);
}

#[test]
fn nothing_is_retried_unless_it_is_asked_for() {
    assert_eq!(ClientConfig::default().wait(0, 0), None);
    let config = ClientConfig {
        max_retry_times: -1,
        ..ClientConfig::default()
    };
    assert_eq!(config.wait(1000, 0), Some(200));
}
