use rstest::rstest;

use super::duration_text;

#[rstest]
#[case::zero(0, "0s")]
#[case::millis(150, "150ms")]
#[case::whole_second(1000, "1s")]
#[case::tenths(1500, "1.5s")]
#[case::minutes(120_000, "2m")]
#[case::hours(5_400_000, "1.5h")]
#[case::days(172_800_000, "2d")]
fn a_duration_reads_as_opensearch_time_value_writes_it(#[case] millis: u64, #[case] text: &str) {
    assert_eq!(duration_text(millis), text);
}
