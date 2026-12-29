use rstest::rstest;

use super::*;

/// 2026-03-15T00:00:00Z.
const NOW: i64 = 1_773_532_800_000;

#[test]
fn what_monitors_and_detectors_leave_goes_to_its_place() {
    let of = |shelf: &Shelf| [shelf.history_at(NOW), shelf.findings_at(NOW)];
    let of_monitors = [
        ".opendistro-alerting-alert-history-write",
        ".opensearch-alerting-finding-history-write",
    ];
    let of_detectors = [
        ".opensearch-sap-alerts-history-2026.03.01-1",
        ".opensearch-sap-findings-2026.03.01-1",
    ];
    assert_eq!(of(&OF_MONITORS), of_monitors);
    assert_eq!(of(&OF_DETECTORS), of_detectors);
}

/// Sixty days before is in January.
#[rstest]
#[case::of_detectors(".opensearch-sap-alerts-history-2025.12.01-1", true)]
#[case::new_of_detectors(".opensearch-sap-alerts-history-2026.01.01-1", false)]
#[case::found_by_detectors(".opensearch-sap-findings-2025.12.01-1", true)]
#[case::the_open_ones_of_detectors(".opensearch-sap-alerts", false)]
#[case::pairs(".opensearch-sap-correlation-history-2025.12.01-1", true)]
#[case::new_pairs(".opensearch-sap-correlation-history-2026.01.01-1", false)]
#[case::those_of_monitors(".opendistro-alerting-alert-history-2025.12.01-1", false)]
#[case::another_index(".kibana", false)]
#[case::the_open_alerts(OPEN, false)]
#[case::another_name(".opensearch-sap-findings-1", false)]
fn a_month_is_deleted_when_all_in_it_is_old(#[case] name: &str, #[case] expected: bool) {
    assert_eq!(is_old(name, NOW), expected);
}
