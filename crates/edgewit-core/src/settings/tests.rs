use std::time::Duration;

use rstest::rstest;

use super::IndexSettings;

#[rstest]
#[case(None, Some(Duration::from_secs(1)))]
#[case(Some("-1"), None)]
#[case(Some("0"), Some(Duration::ZERO))]
#[case(Some("500ms"), Some(Duration::from_millis(500)))]
#[case(Some("30s"), Some(Duration::from_secs(30)))]
#[case(Some("2m"), Some(Duration::from_mins(2)))]
#[case(Some("1h"), Some(Duration::from_hours(1)))]
#[case(Some("1d"), Some(Duration::from_hours(24)))]
#[case(Some("10micros"), Some(Duration::from_micros(10)))]
#[case(Some("10nanos"), Some(Duration::from_nanos(10)))]
#[case(Some("5"), Some(Duration::from_secs(1)))]
#[case(Some("soon"), Some(Duration::from_secs(1)))]
fn refresh_every_reads_time_values(
    #[case] interval: Option<&str>,
    #[case] expected: Option<Duration>,
) {
    let settings = IndexSettings {
        refresh_interval: interval.map(str::to_owned),
        ..IndexSettings::default()
    };
    assert_eq!(settings.refresh_every(), expected);
}
