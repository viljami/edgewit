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
        resolve(expr, DEFAULT, NOW, round_up).unwrap(),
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
        resolve(expr, DEFAULT, NOW, false).unwrap_err().kind,
        crate::error::ErrorKind::ParseException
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
