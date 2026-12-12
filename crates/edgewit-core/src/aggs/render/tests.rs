use rstest::rstest;

use super::*;

#[rstest]
#[case::whole(2.0, "2.0")]
#[case::fraction(0.1, "0.1")]
#[case::negative(-4.0, "-4.0")]
#[case::large(1.0e7, "1.0E7")]
#[case::small(0.000_123_45, "1.2345E-4")]
#[case::high_percent(99.9, "99.9")]
fn doubles_read_as_java_writes_them(#[case] value: f64, #[case] expected: &str) {
    assert_eq!(java_double(value), expected);
}

#[test]
fn empty_stats_show_nulls_and_a_zero_sum() {
    let empty = stats(
        Metric::Stats,
        &Typed::Integer,
        0,
        0.0,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    assert_eq!(
        empty,
        json!({"count": 0, "min": null, "max": null, "avg": null, "sum": 0.0})
    );
}

#[test]
fn boolean_stats_show_booleans() {
    let shown = stats(Metric::Stats, &Typed::Bool, 2, 1.0, 0.0, 1.0);
    assert_eq!(shown["min_as_string"], json!(false));
    assert_eq!(shown["avg_as_string"], json!(true));
}

#[test]
fn unkeyed_percentiles_are_a_list() {
    let shown = percentiles(&[(50.0, 3.3)], false, &Typed::Double);
    assert_eq!(shown, json!({"values": [{"key": 50.0, "value": 3.3}]}));
}
