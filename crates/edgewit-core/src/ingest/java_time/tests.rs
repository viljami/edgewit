//! Java date patterns.

use rstest::rstest;

use super::{Parsed, Pattern};

#[rstest]
#[case(
    "yyyy-MM-dd'T'HH:mm:ss.SSSXXX",
    1_700_000_000_123,
    0,
    "2023-11-14T22:13:20.123Z"
)]
#[case(
    "yyyy-MM-dd'T'HH:mm:ss.SSSXXX",
    1_700_000_000_123,
    7_200_000,
    "2023-11-15T00:13:20.123+02:00"
)]
#[case("dd/MMM/yyyy:HH:mm:ss Z", 0, -25_200_000, "31/Dec/1969:17:00:00 -0700")]
#[case(
    "EEE, d MMMM yy hh:mm a",
    1_700_000_000_000,
    0,
    "Tue, 14 November 23 10:13 PM"
)]
fn dates_are_written_as_java_writes_them(
    #[case] pattern: &str,
    #[case] millis: i64,
    #[case] offset: i64,
    #[case] text: &str,
) {
    assert_eq!(Pattern::new(pattern).unwrap().format(millis, offset), text);
}

#[rstest]
#[case(
    "dd/MMM/yyyy:HH:mm:ss Z",
    "10/Oct/2000:13:55:36 -0700",
    Some(Parsed::Offset(971_211_336_000, -25_200_000))
)]
#[case(
    "yyyy-MM-dd HH:mm:ss",
    "2026-07-01 12:00:00",
    Some(Parsed::Local(1_782_907_200_000))
)]
#[case(
    "yyyy-MM-dd'T'HH:mm:ss.SSSXXX",
    "2026-07-01T12:00:00.250Z",
    Some(Parsed::Offset(1_782_907_200_250, 0))
)]
#[case(
    "d.M.yyyy h:mm a",
    "1.7.2026 1:30 PM",
    Some(Parsed::Local(1_782_912_600_000))
)]
#[case("yyyy-MM-dd", "2026-02-30", None)]
#[case("yyyy-MM-dd", "2026-07-01 trailing", None)]
fn dates_are_read_as_java_reads_them(
    #[case] pattern: &str,
    #[case] text: &str,
    #[case] parsed: Option<Parsed>,
) {
    assert_eq!(Pattern::new(pattern).unwrap().parse(text), parsed);
}

#[test]
fn letters_edgewit_does_not_handle_are_refused() {
    assert!(Pattern::new("yyyy QQQ").is_none());
}
