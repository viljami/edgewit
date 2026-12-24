use jiff::civil::{DateTime, date};
use rstest::rstest;

use super::{day_number, day_numbered, numbered, stamp, time, zone};

#[rstest]
#[case::a_date("2024-01-31", Some("2024-01-31T00:00"))]
#[case::minutes("2024-01-31 10:15", Some("2024-01-31T10:15"))]
#[case::a_fraction("2024-01-31 10:15:30.25", Some("2024-01-31T10:15:30.25"))]
#[case::iso("2024-01-31T10:15:30", Some("2024-01-31T10:15:30"))]
#[case::a_zone("2024-01-31T10:15:30+02:00", Some("2024-01-31T08:15:30"))]
#[case::no_such_day("2023-02-29", None)]
#[case::one_digit("2024-1-31", None)]
#[case::one_digit_of_an_hour("2024-01-31 1:15:30", None)]
#[case::a_leap_second("2024-01-31 10:15:60", None)]
#[case::hours_alone("2024-01-31 10", None)]
fn timestamps_are_read(#[case] text: &str, #[case] read: Option<&str>) {
    let expected: Option<DateTime> = read.and_then(|text| text.parse().ok());

    assert_eq!(stamp(text).ok(), expected);
}

#[rstest]
#[case::alone("10:15:30", Some((10, 15, 30)))]
#[case::after_a_date("2024-01-31 10:15:30", Some((10, 15, 30)))]
#[case::of_a_date("2024-01-31", None)]
#[case::past_a_day("24:00:00", None)]
fn times_are_read(#[case] text: &str, #[case] read: Option<(i8, i8, i8)>) {
    let expected = read.map(|(hour, minute, second)| jiff::civil::time(hour, minute, second, 0));

    assert_eq!(time(text).ok(), expected);
}

#[rstest]
#[case::eight_digits(20_240_131, Some("2024-01-31T00:00"))]
#[case::the_last_of_this_century(690_131, Some("2069-01-31T00:00"))]
#[case::the_first_of_the_last(700_131, Some("1970-01-31T00:00"))]
#[case::a_time(20_240_131_101_530, Some("2024-01-31T10:15:30"))]
#[case::the_first(101, Some("2000-01-01T00:00"))]
#[case::nothing(100, None)]
#[case::no_month(20_241_301, None)]
fn numbers_are_read_as_dates(#[case] number: i64, #[case] read: Option<&str>) {
    assert_eq!(numbered(number), read.and_then(|text| text.parse().ok()));
}

#[test]
fn days_are_numbered_from_the_year_zero() {
    for (day, number) in [
        (date(1970, 1, 1), 719_528),
        (date(1969, 12, 31), 719_527),
        (date(2024, 2, 29), 739_310),
    ] {
        assert_eq!((day_number(day), day_numbered(number)), (number, Some(day)));
    }
    assert_eq!(day_numbered(i64::MIN), None);
}

#[rstest]
#[case("Z", Some(0))]
#[case("+14:00", Some(50_400))]
#[case("-13:59", Some(-50_340))]
#[case("+14:01", None)]
#[case("-14:00", None)]
#[case("+1:00", None)]
#[case("+01:60", None)]
#[case("Nowhere/Land", None)]
fn zones_are_named(#[case] name: &str, #[case] seconds: Option<i32>) {
    let offset = zone(name).map(|zone| zone.to_offset(jiff::Timestamp::UNIX_EPOCH).seconds());

    assert_eq!(offset, seconds);
}
