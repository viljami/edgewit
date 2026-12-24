use rstest::rstest;

use super::*;

#[rstest]
#[case::default(
    "strict_date_optional_time||epoch_millis",
    1_767_225_599_999,
    "2025-12-31T23:59:59.999Z"
)]
#[case::far_future(
    "strict_date_optional_time",
    14_147_339_399_999,
    "2418-04-24T08:29:59.999Z"
)]
#[case::after_the_year_9999(
    "strict_date_optional_time",
    708_961_334_400_000,
    "+24436-02-03T00:00:00.000Z"
)]
#[case::five_digits_of_a_year("yyyyy uuu", 708_961_334_400_000, "24436 24436")]
#[case::day("yyyy-MM-dd", 1_767_139_200_000, "2025-12-31")]
#[case::month("yyyy-MM", 1_769_904_000_000, "2026-02")]
#[case::epoch("epoch_millis", 1_767_225_600_000, "1767225600000")]
#[case::legacy_prefix("8d MMM||yyyy", 1_767_225_600_000, "1 Jan")]
#[case::locale("{fr}8d MMMM||yyyy", 1_767_225_600_000, "1 janvier")]
#[case::quoted("dd/MM/yyyy 'at' HH:mm", 1_767_268_800_000, "01/01/2026 at 12:00")]
fn dates_render_in_their_format(#[case] format: &str, #[case] millis: i64, #[case] expected: &str) {
    assert_eq!(render(format, millis), expected);
}
