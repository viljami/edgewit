use std::time::Duration;

use rstest::rstest;

use super::*;

/// 2026-03-15T00:00:00Z.
const NOW: i64 = 1_773_532_800_000;

#[test]
fn alerts_that_are_over_go_to_the_index_of_their_month() {
    assert_eq!(
        history_at(HISTORY, NOW),
        ".opendistro-alerting-alert-history-2026.03.01-1"
    );
}

/// Sixty days before is in January.
#[rstest]
#[case::the_month_of_the_oldest(".opendistro-alerting-alert-history-2026.01.01-1", false)]
#[case::a_month_that_is_over(".opendistro-alerting-alert-history-2025.12.01-1", true)]
#[case::now(".opendistro-alerting-alert-history-2026.03.01-1", false)]
#[case::findings(".opensearch-alerting-finding-history-2025.12.01-1", true)]
#[case::new_findings(".opensearch-alerting-finding-history-2026.01.01-1", false)]
#[case::of_detectors(".opensearch-sap-alerts-history-2025.12.01-1", true)]
#[case::new_of_detectors(".opensearch-sap-alerts-history-2026.01.01-1", false)]
#[case::found_by_detectors(".opensearch-sap-findings-2025.12.01-1", true)]
#[case::the_open_ones_of_detectors(".opensearch-sap-alerts", false)]
#[case::pairs(".opensearch-sap-correlation-history-2025.12.01-1", true)]
#[case::new_pairs(".opensearch-sap-correlation-history-2026.01.01-1", false)]
#[case::comments(".opensearch-alerting-comments-history-2025.12.01-1", true)]
#[case::new_comments(".opensearch-alerting-comments-history-2026.01.01-1", false)]
#[case::another_index(".kibana", false)]
#[case::the_open_alerts(OPEN, false)]
#[case::another_name(".opendistro-alerting-alert-history-1", false)]
fn a_month_is_deleted_when_all_in_it_is_old(#[case] name: &str, #[case] expected: bool) {
    assert_eq!(is_old(name, limits::DEFAULT, NOW), expected);
}

/// 20 days for alerts, 50 for findings and 80 for comments end in February, January and December.
#[rstest]
#[case::alerts(".opendistro-alerting-alert-history-2026.01.01-1", true)]
#[case::new_alerts(".opendistro-alerting-alert-history-2026.02.01-1", false)]
#[case::findings(".opensearch-alerting-finding-history-2025.12.01-1", true)]
#[case::new_findings(".opensearch-alerting-finding-history-2026.01.01-1", false)]
#[case::comments(".opensearch-alerting-comments-history-2025.11.01-1", true)]
#[case::new_comments(".opensearch-alerting-comments-history-2025.12.01-1", false)]
#[case::detectors_keep_sixty_days(".opensearch-sap-alerts-history-2026.01.01-1", false)]
fn each_history_has_its_own_retention(#[case] name: &str, #[case] expected: bool) {
    let days = |days: u64| Duration::from_secs(days * 86_400);
    let limits = limits::Limits {
        alerts_kept: days(20),
        findings_kept: days(50),
        comments_kept: days(80),
        ..limits::DEFAULT
    };
    assert_eq!(is_old(name, limits, NOW), expected);
}
