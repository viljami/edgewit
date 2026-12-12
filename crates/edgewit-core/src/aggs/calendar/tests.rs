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
