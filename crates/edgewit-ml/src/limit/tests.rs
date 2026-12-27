use std::time::Duration;

use rstest::rstest;
use serde_json::json;

use super::*;

fn limit(limit: &str, unit: &str) -> Limit {
    Limit::read(&json!({"limit": limit, "unit": unit})).unwrap()
}

fn whose(user: Option<&str>) -> Whose {
    ("m".to_owned(), user.map(str::to_owned))
}

#[rstest]
#[case::text(json!({"limit": "2.5", "unit": "MINUTES"}), json!({"limit": "2.5", "unit": "MINUTES"}))]
#[case::number(json!({"limit": 3, "unit": "DAYS"}), json!({"limit": "3", "unit": "DAYS"}))]
#[case::none_at_all(json!({"limit": "0"}), json!({"limit": "0"}))]
#[case::only_a_unit(json!({"unit": "SECONDS"}), json!({"unit": "SECONDS"}))]
fn a_limit_is_kept_as_it_was_written(
    #[case] body: serde_json::Value,
    #[case] kept: serde_json::Value,
) {
    let read = Limit::read(&body).unwrap();
    assert_eq!(json!(read), kept);
    assert!(!read.is_empty());
}

#[test]
fn a_limit_can_say_nothing() {
    assert!(Limit::read(&json!({})).unwrap().is_empty());
}

#[rstest]
#[case::below_zero(json!({"limit": "-1"}), "Limit field must be a positive number.")]
#[case::no_number(json!({"limit": "x"}), "Limit field must be a positive number.")]
#[case::endless(json!({"limit": "inf"}), "Limit field must be a positive number.")]
#[case::other_unit(json!({"unit": "NOPE"}), "No enum constant java.util.concurrent.TimeUnit.NOPE")]
fn a_limit_that_cannot_be_used_is_refused(#[case] body: serde_json::Value, #[case] reason: &str) {
    assert_eq!(Limit::read(&body).unwrap_err().reason, reason);
}

#[test]
fn a_change_keeps_what_it_does_not_name() {
    let mut kept = limit("1", "HOURS");
    kept.update(Limit::read(&json!({"limit": "2"})).unwrap());
    assert_eq!(kept, limit("2", "HOURS"));
    kept.update(Limit::read(&json!({"unit": "DAYS"})).unwrap());
    assert_eq!(kept, limit("2", "DAYS"));
}

#[rstest]
#[case::nanoseconds("NANOSECONDS", 1e-9)]
#[case::microseconds("MICROSECONDS", 1e-6)]
#[case::milliseconds("MILLISECONDS", 1e-3)]
#[case::seconds("SECONDS", 1.0)]
#[case::minutes("MINUTES", 60.0)]
#[case::hours("HOURS", 3600.0)]
#[case::days("DAYS", 86400.0)]
fn a_unit_has_its_length(#[case] unit: &str, #[case] seconds: f64) {
    let (most, rate) = limit("4", unit).shared(2).unwrap();
    assert_eq!((most, rate.to_bits()), (2.0, (2.0 / seconds).to_bits()));
}

#[test]
fn requests_grow_again_with_time() {
    let mut buckets = Buckets::default();
    let (limit, start) = (limit("2", "MINUTES"), Instant::now());
    let mut at =
        |seconds| buckets.take(whose(None), &limit, 0, start + Duration::from_secs(seconds));
    assert_eq!([at(0), at(0), at(0)], [true, true, false]);
    assert_eq!([at(20), at(31), at(31)], [false, true, false]);
    // A long rest saves no more than the limit.
    assert_eq!([at(900), at(900), at(900)], [true, true, false]);
}

#[test]
fn nodes_share_a_limit() {
    let mut buckets = Buckets::default();
    let (limit, now) = (limit("4", "HOURS"), Instant::now());
    let mut take = |nodes| buckets.take(whose(None), &limit, nodes, now);
    assert_eq!([take(2), take(2), take(2)], [true, true, false]);
    // One of them leaves.
    assert!(take(1));
}

#[test]
fn a_node_lets_something_through_when_its_share_is_less_than_one() {
    let mut buckets = Buckets::default();
    let (limit, now) = (limit("1", "HOURS"), Instant::now());
    let mut take = || buckets.take(whose(None), &limit, 3, now);
    assert_eq!([take(), take()], [true, false]);
}

#[test]
fn each_user_has_requests_of_their_own() {
    let mut buckets = Buckets::default();
    let (one, now) = (limit("1", "HOURS"), Instant::now());
    for user in [None, Some("ada"), Some("bob")] {
        assert!(buckets.take(whose(user), &one, 1, now));
        assert!(!buckets.take(whose(user), &one, 1, now));
    }
    // A new limit begins anew.
    assert!(buckets.take(whose(None), &limit("2", "HOURS"), 1, now));
}

#[test]
fn a_model_that_is_gone_is_forgotten() {
    let mut buckets = Buckets::default();
    let (limit, now) = (limit("1", "HOURS"), Instant::now());
    assert!(buckets.take(whose(None), &limit, 1, now));
    buckets.keep(|model| model == "m");
    assert!(!buckets.take(whose(None), &limit, 1, now));
    buckets.keep(|model| model != "m");
    assert!(buckets.take(whose(None), &limit, 1, now));
}

#[rstest]
#[case::no_unit(json!({"limit": "0"}))]
#[case::no_number(json!({"unit": "DAYS"}))]
fn half_a_limit_limits_nothing(#[case] body: serde_json::Value) {
    let limit = Limit::read(&body).unwrap();
    let mut buckets = Buckets::default();
    let now = Instant::now();
    assert!((0..5).all(|_| buckets.take(whose(None), &limit, 1, now)));
}
