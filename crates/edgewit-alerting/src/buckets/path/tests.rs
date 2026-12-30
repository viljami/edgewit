use rstest::rstest;
use serde_json::json;

use super::*;

fn bucket() -> Value {
    json!({
        "key": 200,
        "doc_count": 3,
        "m": {"value": 5.0},
        "none": {"value": null},
        "s": {"max": 9.0, "std_deviation_bounds": {"upper": 8.0}},
        "p": {"values": {"50.0": 4.0}},
        "by": {"buckets": [
            {"key": "a", "doc_count": 1, "m": {"value": 1.0}},
            {"key": 7, "doc_count": 2, "m": {"value": 2.0}},
            {"key": 1, "key_as_string": "true", "doc_count": 3},
        ]},
        "names": {"buckets": {"err": {"doc_count": 4}}},
        "one": {"doc_count": 6, "m": {"value": 7.0}},
    })
}

#[rstest]
#[case::count("_count", Some(3.0))]
#[case::key("_key", Some(200.0))]
#[case::metric("m", Some(5.0))]
#[case::metric_by_name("m.value", Some(5.0))]
#[case::statistic("s.max", Some(9.0))]
#[case::bound("s.std_upper", Some(8.0))]
#[case::percentile("p[50.0]", Some(4.0))]
#[case::inside("one > m", Some(7.0))]
#[case::count_inside("one>_count", Some(6.0))]
#[case::named_bucket("names['err']>_count", Some(4.0))]
#[case::bucket_by_text("by['a']>m", Some(1.0))]
#[case::bucket_by_number("by['7']>m", Some(2.0))]
#[case::bucket_by_shown_key("by['true']>_count", Some(3.0))]
#[case::no_such_bucket("by['zz']>m", None)]
#[case::buckets("by._bucket_count", Some(3.0))]
#[case::buckets_as_a_step("by>_bucket_count", Some(3.0))]
#[case::named_buckets("names._bucket_count", Some(1.0))]
#[case::nothing("zz", None)]
#[case::nothing_inside("zz>m", None)]
#[case::no_such_metric("zz.max", None)]
fn a_path_leads_to_a_number(#[case] path: &str, #[case] expected: Option<f64>) {
    assert_eq!(number(&bucket(), path, false), Ok(expected));
}

#[rstest]
#[case::null("none", 3)]
#[case::an_empty_bucket("m", 0)]
fn a_gap_is_no_number_or_zero(#[case] path: &str, #[case] count: u64) {
    let mut bucket = bucket();
    bucket["doc_count"] = json!(count);
    let gap = number(&bucket, path, false).unwrap().unwrap();
    assert!(gap.is_nan());
    assert_eq!(number(&bucket, path, true), Ok(Some(0.0)));
}

#[test]
fn the_count_of_an_empty_bucket_is_no_gap() {
    assert_eq!(
        number(&json!({"doc_count": 0}), "_count", false),
        Ok(Some(0.0))
    );
}

#[rstest]
#[case::several("s", "[s] leads to several numbers, or none, in a bucket")]
#[case::buckets("by", "[by] leads to several numbers, or none, in a bucket")]
#[case::statistic("s.zz", "[s.zz] leads to no number in a bucket")]
fn a_path_to_something_else_is_an_error(#[case] path: &str, #[case] reason: &str) {
    assert_eq!(number(&bucket(), path, false), Err(reason.to_owned()));
}

#[test]
fn a_text_as_key_is_no_number() {
    let reason = "[_key] leads to no number in a bucket".to_owned();
    assert_eq!(number(&json!({"key": "a"}), "_key", false), Err(reason));
}
