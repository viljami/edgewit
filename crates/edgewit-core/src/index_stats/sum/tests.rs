//! Adding the statistics of shards.

use rstest::rstest;

use super::*;

#[rstest]
#[case::numbers(json!({"docs": {"count": 2}}), json!({"docs": {"count": 3}}), json!({"docs": {"count": 5}}))]
#[case::one_has_more(json!({"a": 1}), json!({"b": {"c": 2}}), json!({"a": 1, "b": {"c": 2}}))]
#[case::the_newest_time(
    json!({"max_last_index_request_timestamp": 9}),
    json!({"max_last_index_request_timestamp": 7}),
    json!({"max_last_index_request_timestamp": 9})
)]
#[case::the_oldest_age(
    json!({"earliest_last_modified_age": 4}),
    json!({"earliest_last_modified_age": 7}),
    json!({"earliest_last_modified_age": 7})
)]
#[case::none_stays_none(json!({"max_seq_no": -1}), json!({"max_seq_no": -1}), json!({"max_seq_no": -1}))]
#[case::flags(json!({"is_throttled": false}), json!({"is_throttled": false}), json!({"is_throttled": false}))]
#[case::lists(json!({"0": [{"docs": 1}]}), json!({"0": [{"docs": 2}]}), json!({"0": [{"docs": 1}, {"docs": 2}]}))]
#[case::the_time_in_words(
    json!({"time_in_millis": 900, "getTime": "900ms"}),
    json!({"time_in_millis": 600, "getTime": "600ms"}),
    json!({"time_in_millis": 1500, "getTime": "1.5s"})
)]
fn statistics_add_up(#[case] mut sum: Value, #[case] more: Value, #[case] both: Value) {
    add(&mut sum, &more);
    assert_eq!(sum, both);
}
