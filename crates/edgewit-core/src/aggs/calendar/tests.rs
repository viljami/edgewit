use rstest::rstest;

use super::*;

const AT: i64 = 1_767_268_800_000; // 2026-01-01T12:00:00Z, a Thursday

#[rstest]
#[case::day(Interval::Calendar(Calendar::Day), 1_767_225_600_000)]
#[case::week(Interval::Calendar(Calendar::Week), 1_766_966_400_000)]
#[case::month(Interval::Calendar(Calendar::Month), 1_767_225_600_000)]
#[case::year(Interval::Calendar(Calendar::Year), 1_767_225_600_000)]
#[case::twelve_hours(Interval::Fixed(43_200_000), 1_767_268_800_000)]
fn times_round_down_to_their_bucket(#[case] interval: Interval, #[case] expected: i64) {
    assert_eq!(round(interval, AT), expected);
}

#[rstest]
#[case::month(
    Interval::Calendar(Calendar::Month),
    1_764_547_200_000,
    1_767_225_600_000
)]
#[case::quarter(
    Interval::Calendar(Calendar::Quarter),
    1_767_225_600_000,
    1_775_001_600_000
)]
#[case::week(
    Interval::Calendar(Calendar::Week),
    1_766_966_400_000,
    1_767_571_200_000
)]
fn the_next_key_is_one_unit_later(
    #[case] interval: Interval,
    #[case] key: i64,
    #[case] expected: i64,
) {
    assert_eq!(next(interval, key), expected);
}

const HOURS: i64 = 6 * HOUR;

fn rounding(interval: Interval, offset: i64, zone: &Zone) -> Rounding<'_> {
    Rounding {
        interval,
        offset,
        zone,
    }
}

#[rstest]
#[case::after(HOURS, AT - 12 * HOUR + HOURS)]
#[case::before(-HOURS, AT - 12 * HOUR - HOURS)]
#[case::later_than_the_time(13 * HOUR, AT - 36 * HOUR + 13 * HOUR)]
fn an_offset_moves_the_buckets(#[case] offset: i64, #[case] expected: i64) {
    let days = rounding(Interval::Calendar(Calendar::Day), offset, &Zone::UTC);
    assert_eq!(days.round(AT), expected);
    assert_eq!(days.round(expected), expected);
    assert_eq!(days.round(expected - 1), expected - DAY);
    assert_eq!(days.next(expected), expected + DAY);
    assert_eq!(days.bare(AT), AT - 12 * HOUR);
    assert_eq!(days.shifted(AT), AT + offset);
}

#[test]
fn the_offset_counts_from_local_midnight() {
    let helsinki = Zone::parse("Europe/Helsinki").unwrap();
    let days = rounding(Interval::Calendar(Calendar::Day), HOURS, &helsinki);
    let six = AT - 12 * HOUR - 2 * HOUR + HOURS;
    assert_eq!((days.round(AT), days.next(six)), (six, six + DAY));
}

#[rstest]
#[case::first(i64::MIN)]
#[case::last(i64::MAX)]
fn the_ends_of_time_have_a_bucket(#[case] millis: i64) {
    let years = rounding(Interval::Calendar(Calendar::Year), -DAY, &Zone::UTC);
    let key = years.round(millis);
    assert!(years.next(key) > key);
}

#[rstest]
#[case::minute(Interval::Calendar(Calendar::Minute), MINUTE)]
#[case::hour(Interval::Calendar(Calendar::Hour), HOUR)]
#[case::day(Interval::Calendar(Calendar::Day), DAY)]
#[case::week(Interval::Calendar(Calendar::Week), 7 * DAY)]
#[case::month(Interval::Calendar(Calendar::Month), 30 * DAY)]
#[case::quarter(Interval::Calendar(Calendar::Quarter), 91 * DAY)]
#[case::year(Interval::Calendar(Calendar::Year), 365 * DAY)]
#[case::fixed(Interval::Fixed(90), 90)]
fn a_thousand_buckets_are_at_most_as_many(#[case] interval: Interval, #[case] about: i64) {
    let least = rounding(interval, 0, &Zone::UTC).least_between(0, 1000 * about);
    assert!((450..=1000).contains(&least), "{least}");
}
