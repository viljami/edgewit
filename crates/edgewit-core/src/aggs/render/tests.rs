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
