use rstest::rstest;

use super::*;

#[test]
fn averages_are_of_the_last_transfers() {
    let mut stats = Stats::default();
    assert_eq!(stats.averages(), Averages::default());
    stats.succeeded(1_000_000, Duration::from_secs(9));
    for _ in 0..WINDOW - 1 {
        stats.succeeded(100, Duration::from_millis(50));
    }
    stats.succeeded(300, Duration::from_micros(900));
    let averages = stats.averages();
    let expected = Averages {
        bytes: 110.0,
        ms: 47.5,
        bytes_per_sec: 1900.0,
    };
    assert_eq!(averages, expected);
}

#[test]
fn a_failure_counts_until_the_next_success() {
    let mut stats = Stats::default();
    stats.failed(7);
    stats.failed(7);
    assert_eq!(
        (stats.failed_in_a_row, stats.failed, stats.failed_bytes),
        (2, 2, 14)
    );
    stats.succeeded(5, Duration::from_millis(2));
    assert_eq!(
        (stats.failed_in_a_row, stats.failed, stats.succeeded),
        (0, 2, 1)
    );
    assert_eq!((stats.started, stats.started_bytes), (3, 19));
    assert_eq!((stats.last_bytes, stats.succeeded_bytes), (5, 5));
    assert_eq!(stats.took, Duration::from_millis(2));
}

#[rstest]
#[case(0, 0.0)]
#[case(4_294_967_295, 4_294_967_295.0)]
#[case(12_884_901_889, 12_884_901_889.0)]
fn a_count_as_a_float(#[case] number: u64, #[case] float: f64) {
    assert!((as_f64(number) - float).abs() < f64::EPSILON);
}
