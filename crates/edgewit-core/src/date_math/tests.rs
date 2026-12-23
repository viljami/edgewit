use rstest::rstest;

use super::*;

const DEFAULT: &str = "strict_date_optional_time||epoch_millis";
/// 2026-03-15T10:30:00Z, a Sunday.
const NOW: i64 = 1_773_570_600_000;

#[rstest]
#[case("now", false, NOW)]
#[case("now-1d", false, NOW - DAY)]
#[case("now+2h", false, NOW + 7_200_000)]
#[case("now/d", false, 1_773_532_800_000)]
#[case("now/d", true, 1_773_619_199_999)]
#[case("now-1M/M", false, 1_769_904_000_000)]
#[case("now/w", false, 1_773_014_400_000)]
#[case("now/y", true, 1_798_761_599_999)]
#[case("2026-01-01||+1d", false, 1_767_312_000_000)]
#[case("2026-01-01||/d", true, 1_767_311_999_999)]
#[case("2026-01-31||+1M", false, 1_772_236_800_000)]
#[case("2026-01-02", false, 1_767_312_000_000)]
#[case("2026-01-02", true, 1_767_398_399_999)]
#[case("1767312000000", true, 1_767_312_000_000)]
fn expressions_resolve(#[case] expr: &str, #[case] round_up: bool, #[case] expected: i64) {
    assert_eq!(
        resolve(expr, DEFAULT, NOW, round_up, &Zone::UTC).unwrap(),
        expected,
        "{expr}"
    );
}

#[rstest]
#[case("yesterday")]
#[case("now-1x")]
#[case("now*2d")]
#[case("bad||+1d")]
fn bad_expressions_are_parse_errors(#[case] expr: &str) {
    assert_eq!(
        resolve(expr, DEFAULT, NOW, false, &Zone::UTC)
            .unwrap_err()
            .kind,
        crate::error::ErrorKind::ParseException
    );
}

#[rstest]
#[case::the_day_so_far("now/d", false, 1_773_525_600_000)]
#[case::the_whole_day("now/d", true, 1_773_611_999_999)]
#[case::a_day_of_23_hours("2026-03-29||/d", true, 1_774_817_999_999)]
#[case::a_date("2026-03-29", true, 1_774_817_999_999)]
#[case::an_hour_past_the_change("2026-03-29T02:30||+1h", false, 1_774_747_800_000)]
#[case::an_offset("2026-03-29T00:00Z", false, 1_774_742_400_000)]
fn a_zone_has_its_own_days(#[case] expr: &str, #[case] round_up: bool, #[case] expected: i64) {
    let helsinki = Zone::parse("Europe/Helsinki").unwrap();
    assert_eq!(
        resolve(expr, DEFAULT, NOW, round_up, &helsinki).unwrap(),
        expected,
        "{expr}"
    );
}

#[test]
fn the_unparsable_message_repeats_itself_like_opensearch() {
    assert_eq!(
        unparsable("yesterday", DEFAULT).reason,
        "failed to parse date field [yesterday] with format [strict_date_optional_time||epoch_millis]: [failed to \
         parse date field [yesterday] with format [strict_date_optional_time||epoch_millis]]"
    );
}
