use rstest::rstest;

use super::Zone;

const HOUR: i64 = 3_600_000;
/// 2026-01-15T00:00:00Z and 2026-07-15T00:00:00Z.
const WINTER: i64 = 1_768_435_200_000;
const SUMMER: i64 = 1_784_073_600_000;

#[rstest]
#[case::utc("UTC", Some(Zone::UTC))]
#[case::z("Z", Some(Zone::UTC))]
#[case::offset("+02:00", Some(Zone::Fixed(2 * HOUR)))]
#[case::compact("-0530", Some(Zone::Fixed(-(5 * HOUR + 30 * 60_000))))]
#[case::hours("+3", Some(Zone::Fixed(3 * HOUR)))]
#[case::prefixed("UTC+01:00", Some(Zone::Fixed(HOUR)))]
#[case::named("Europe/Helsinki", Some(Zone::Named(jiff::tz::db().get("Europe/Helsinki").unwrap())))]
#[case::unknown("Mars/Olympus", None)]
#[case::too_far("+19:00", None)]
fn parses_zone_ids(#[case] id: &str, #[case] expected: Option<Zone>) {
    assert_eq!(Zone::parse(id), expected);
}

#[test]
fn a_named_zone_follows_daylight_saving() {
    let helsinki = Zone::parse("Europe/Helsinki").unwrap();
    assert_eq!(helsinki.offset_at(WINTER), 2 * HOUR);
    assert_eq!(helsinki.offset_at(SUMMER), 3 * HOUR);
    assert_eq!(helsinki.to_utc(WINTER), WINTER - 2 * HOUR);
    assert_eq!(helsinki.fixed(), None);
}

#[test]
fn a_local_time_in_a_gap_moves_past_it() {
    // 2026-03-29T03:30 does not exist in Helsinki: clocks go from 03:00 to 04:00 (01:00Z).
    let helsinki = Zone::parse("Europe/Helsinki").unwrap();
    let gap = 1_774_755_000_000; // 2026-03-29T03:30:00 as a local time
    assert_eq!(helsinki.to_utc(gap), 1_774_746_000_000); // 2026-03-29T01:00:00Z
}
