use std::cmp::Ordering;

use rstest::rstest;

use super::*;

#[rstest]
#[case::small(42, 42.0)]
#[case::epoch_millis(1_767_225_600_000, 1_767_225_600_000.0)]
#[case::rounded(9_007_199_254_740_993, 9_007_199_254_740_992.0)]
#[case::negative(-5_000_000_000, -5_000_000_000.0)]
fn longs_widen_as_java_does(#[case] n: i64, #[case] expected: f64) {
    assert_eq!(to_f64(n).to_bits(), expected.to_bits());
}

#[rstest]
#[case::numbers(Key::Long(2), Key::Double(2.5), Ordering::Less)]
#[case::bytes(Key::Text("A".into()), Key::Text("a".into()), Ordering::Less)]
#[case::numbers_first(Key::Double(9.0), Key::Text("0".into()), Ordering::Less)]
fn keys_order_numerically_then_by_bytes(
    #[case] a: Key,
    #[case] b: Key,
    #[case] expected: Ordering,
) {
    assert_eq!(a.cmp(&b), expected);
}

#[test]
fn missing_values_read_as_the_field_does() {
    assert_eq!(
        Typed::Bool.read(&serde_json::json!("true")),
        Some(Val::Int(1))
    );
    assert_eq!(
        Typed::Integer.read(&serde_json::json!(100)),
        Some(Val::Int(100))
    );
    assert_eq!(
        Typed::Date("strict_date_optional_time".into()).read(&serde_json::json!("1970-01-02")),
        Some(Val::Int(86_400_000))
    );
}

#[test]
fn numeric_missing_values_read_as_java_doubles() {
    let read = |typed: Typed, text: &str| typed.read(&serde_json::json!(text));
    assert_eq!(read(Typed::Integer, "1e3"), Some(Val::Int(1000)));
    assert_eq!(read(Typed::Integer, "1.5"), Some(Val::Float(1.5)));
    assert_eq!(
        read(Typed::Unsigned, "18446744073709551615"),
        Some(Val::Big(u64::MAX))
    );
    assert_eq!(read(Typed::Unsigned, "7"), Some(Val::Int(7)));
    assert_eq!(read(Typed::Unsigned, "-7"), None);
    assert_eq!(read(Typed::Double, " 2.5d"), Some(Val::Float(2.5)));
    assert_eq!(read(Typed::Double, "inf"), None);
    assert_eq!(read(Typed::Integer, "none"), None);
    assert_eq!(read(Typed::Double, ".5"), Some(Val::Float(0.5)));
    assert_eq!(
        read(Typed::Double, "-Infinity"),
        Some(Val::Float(f64::NEG_INFINITY))
    );
    // 2^63 is no long: it reads as a double.
    assert_eq!(
        read(Typed::Integer, "9223372036854775808.0"),
        Some(Val::Float(9_223_372_036_854_775_808.0))
    );
    assert_eq!(
        read(Typed::Integer, "-9.223372036854775808e18"),
        Some(Val::Int(i64::MIN))
    );
}
