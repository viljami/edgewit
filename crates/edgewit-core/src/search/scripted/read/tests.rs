use rstest::rstest;

use super::*;

const NUMBERS: [f64; 4] = [1.0, 2.0, 4.0, 13.0];

#[rstest]
#[case(Read::First, 1.0, 0.0)]
#[case(Read::Last, 13.0, 0.0)]
#[case(Read::Sum, 20.0, 0.0)]
#[case(Read::Mean, 5.0, 0.0)]
#[case(Read::Median, 3.0, 0.0)]
#[case(Read::Count, 4.0, 0.0)]
#[case(Read::IsEmpty, 0.0, 1.0)]
fn values_are_summed_up(#[case] read: Read, #[case] of_all: f64, #[case] of_none: f64) {
    let near = |a: f64, b: f64| (a - b).abs() < f64::EPSILON;
    assert!(near(read.of(&NUMBERS), of_all));
    assert!(near(read.of(&[]), of_none));
}

#[test]
fn the_middle_of_an_odd_count_is_one_of_the_values() {
    assert!((Read::Median.of(&NUMBERS[..3]) - 2.0).abs() < f64::EPSILON);
}

/// 5 January 2025, a Sunday, at 13:45:59.123, and 1 January 45 BC, another Sunday.
#[rstest]
#[case("era", 1.0, 0.0)]
#[case("centuryOfEra", 20.0, 0.0)]
#[case("yearOfEra", 2025.0, 45.0)]
#[case("yearOfCentury", 25.0, 45.0)]
#[case("year", 2025.0, -44.0)]
#[case("weekyear", 2025.0, -45.0)]
#[case("weekOfWeekyear", 1.0, 52.0)]
#[case("monthOfYear", 1.0, 1.0)]
#[case("dayOfYear", 5.0, 1.0)]
#[case("dayOfMonth", 5.0, 1.0)]
#[case("dayOfWeek", 7.0, 7.0)]
#[case("hourOfDay", 13.0, 0.0)]
#[case("minuteOfDay", 825.0, 0.0)]
#[case("minuteOfHour", 45.0, 0.0)]
#[case("secondOfDay", 49559.0, 0.0)]
#[case("secondOfMinute", 59.0, 0.0)]
#[case("millisOfDay", 49_559_123.0, 0.0)]
#[case("millisOfSecond", 123.0, 0.0)]
fn moments_have_parts(#[case] name: &str, #[case] new: f64, #[case] old: f64) {
    let read = of_date_object(&Part::Member(name.to_owned())).unwrap();
    let getter = format!("get{}{}", name[..1].to_ascii_uppercase(), &name[1..]);
    assert_eq!(of_date_object(&Part::Method(getter)), Some(read));
    for (at, expected) in [
        ("2025-01-05T13:45:59.123Z", new),
        ("-000044-01-01T00:00:00Z", old),
    ] {
        let at: Timestamp = at.parse().unwrap();
        let found = read.of(&[at.as_millisecond().as_()]);
        assert!((found - expected).abs() < f64::EPSILON, "{at}: {found}");
    }
}

#[test]
fn a_moment_beyond_the_calendar_is_0() {
    assert!(Read::Date(Unit::Year).of(&[1e18]).abs() < f64::EPSILON);
}
