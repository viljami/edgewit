use rstest::rstest;

use super::*;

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

#[rstest]
#[case::utc("UTC", "+00:00")]
#[case::east("+3", "+03:00")]
#[case::west("-0530", "-05:30")]
#[case::named("Europe/Helsinki", "Europe/Helsinki")]
fn a_zone_shows_its_id(#[case] zone: &str, #[case] id: &str) {
    assert_eq!(Zone::parse(zone).unwrap().id(), id);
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

#[rstest]
#[case::skipped("Europe/Helsinki", 1_774_755_000_000, None, 1_774_747_800_000)]
#[case::repeated("Europe/Helsinki", 1_792_899_000_000, None, 1_792_888_200_000)]
#[case::repeated_with_the_later_offset("Europe/Helsinki", 1_792_899_000_000, Some(2 * HOUR), 1_792_891_800_000)]
#[case::once("Europe/Helsinki", WINTER, None, WINTER - 2 * HOUR)]
#[case::offset("+03:00", WINTER, None, WINTER - 3 * HOUR)]
fn a_local_time_names_an_instant(
    #[case] zone: &str,
    #[case] local: i64,
    #[case] preferred: Option<i64>,
    #[case] expected: i64,
) {
    let zone = Zone::parse(zone).unwrap();
    assert_eq!(zone.instant(local, preferred), expected);
}

#[rstest]
#[case(
    "bogus",
    "java.time.zone.ZoneRulesException: Unknown time-zone ID: bogus"
)]
#[case(
    "5",
    "java.time.DateTimeException: Invalid ID for ZoneOffset, invalid format: 5"
)]
#[case(
    "-19:00",
    "java.time.DateTimeException: Zone offset hours not in valid range: value -19 is not in the range -18 to 18"
)]
#[case(
    "+180",
    "java.time.DateTimeException: Invalid ID for ZoneOffset, invalid format: +180"
)]
#[case(
    "ab/1",
    "java.time.zone.ZoneRulesException: Unknown time-zone ID: ab/1"
)]
#[case(
    "/ab",
    "java.time.DateTimeException: Invalid ID for region-based ZoneId, invalid format: /ab"
)]
#[case(
    "9ab",
    "java.time.DateTimeException: Invalid ID for region-based ZoneId, invalid format: 9ab"
)]
#[case(
    "a!b",
    "java.time.DateTimeException: Invalid ID for region-based ZoneId, invalid format: a!b"
)]
fn an_unknown_zone_fails_as_java_does(#[case] id: &str, #[case] reason: &str) {
    assert_eq!(Zone::of_query(id).unwrap_err().reason, reason);
}

/// The zone that an aggregation takes from its `time_zone`, or its error's class and reason in Java.
#[rstest]
#[case::id(r#""Europe/Helsinki""#, Ok(Zone::parse("Europe/Helsinki").unwrap()))]
#[case::hours("3", Ok(Zone::Fixed(3 * HOUR)))]
#[case::hours_behind("-3.9", Ok(Zone::Fixed(-3 * HOUR)))]
#[case::unknown(r#""Nope""#, Err((ErrorKind::ZoneRulesException, "Unknown time-zone ID: Nope")))]
#[case::too_far(r#""+25:00""#, Err((ErrorKind::DateTimeException, "Zone offset hours not in valid range: value 25 is not in the range -18 to 18")))]
fn an_aggregation_takes_an_id_or_hours(
    #[case] zone: &str,
    #[case] expected: Result<Zone, (ErrorKind, &str)>,
) {
    let body = crate::json_tree::parse(&format!(r#"{{"time_zone": {zone}}}"#)).unwrap();
    let Kind::Object(fields) = &body.kind else {
        panic!("{body:?}");
    };

    let taken = Zone::of_agg("date_histogram", &fields[0]);

    let taken = taken.map_err(|error| {
        let java = error.detail.unwrap().caused_by.unwrap();
        (java.kind, java.reason)
    });
    assert_eq!(
        taken,
        expected.map_err(|(kind, why)| (kind, why.to_owned()))
    );
}
