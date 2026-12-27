use std::time::Duration;

use rstest::rstest;

use super::*;

/// OpenSearch 3.10.1's words.
#[rstest]
#[case::timeout(
    TIMEOUT,
    "x",
    "failed to parse setting [search.default_search_timeout] with value [x] as a time value: unit is missing or unrecognized"
)]
#[case::buckets_of_text(
    MAX_BUCKETS,
    "x",
    "Failed to parse value [x] for setting [search.max_buckets]"
)]
#[case::buckets(
    MAX_BUCKETS,
    "-1",
    "Failed to parse value [-1] for setting [search.max_buckets] must be >= 0"
)]
#[case::reduced(
    REDUCED,
    "1",
    "Failed to parse value [1] for setting [search.batched_reduce_size] must be >= 2"
)]
#[case::concurrent(
    CONCURRENT,
    "0",
    "Failed to parse value [0] for setting [search.max_concurrent_shard_requests] must be >= 1"
)]
#[case::overrides(
    OVERRIDE,
    "x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
fn a_value_that_a_setting_does_not_take_is_refused(
    #[case] name: &str,
    #[case] text: &str,
    #[case] why: &str,
) {
    let refused = check(name, Some(text)).map_err(|refused| refused.reason);
    assert_eq!(
        refused,
        Err(format!("Invalid value '{text}' for {name}: {why}"))
    );
}

#[rstest]
#[case(TIMEOUT, "1s")]
#[case(CANCEL_AFTER, "-1")]
#[case(MAX_BUCKETS, "0")]
#[case(REDUCED, "2")]
#[case(CONCURRENT, "1")]
#[case(OVERRIDE, "false")]
fn a_setting_takes_a_value_and_none(#[case] name: &str, #[case] text: &str) {
    assert_eq!(check(name, Some(text)), Ok(()));
    assert_eq!(check(name, None), Ok(()));
}

#[test]
fn what_is_not_set_says_nothing() {
    let none = Settings::new();
    assert_eq!(time(&none, TIMEOUT), None);
    assert_eq!(max_buckets(&none), None);
    assert!(!overrides(&none));
}

#[test]
fn settings_have_values() {
    let set = [
        (TIMEOUT, "2s"),
        (CANCEL_AFTER, "-1"),
        (MAX_BUCKETS, "7"),
        (OVERRIDE, "true"),
    ];
    let set: Settings = set
        .map(|(name, text)| (name.to_owned(), text.to_owned()))
        .into();
    assert_eq!(time(&set, TIMEOUT), Some(("2s", Duration::from_secs(2))));
    assert_eq!(time(&set, CANCEL_AFTER), None);
    assert_eq!(max_buckets(&set), Some(7));
    assert!(overrides(&set));
}

#[test]
fn values_give_way_only_when_told_to() {
    let set = [(OVERRIDE.to_owned(), "false".to_owned())].into();
    assert!(!overrides(&set));
}
