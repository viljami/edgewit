use rstest::rstest;

use super::{selected_index_metrics, selected_metrics};

const PATH: &str = "/_nodes/stats/x";

/// The kind and reason of `error`, which must be OpenSearch's `illegal_argument_exception` naming the request path.
fn assert_refused(error: &edgewit_core::error::IndexError, expected: &str) {
    assert_eq!(
        (error.kind, error.reason.as_str()),
        (
            edgewit_core::error::ErrorKind::IllegalArgumentException,
            format!("request [{PATH}] {expected}").as_str()
        )
    );
}

#[test]
fn no_list_or_all_selects_every_metric() {
    assert_eq!(selected_metrics(PATH, None, None).unwrap(), super::METRICS);
    assert_eq!(
        selected_metrics(PATH, Some("_all"), None).unwrap(),
        selected_metrics(PATH, None, None).unwrap()
    );
}

#[test]
fn named_metrics_keep_opensearchs_order() {
    assert_eq!(
        selected_metrics(PATH, Some("fs,os,jvm"), None).unwrap(),
        ["os", "jvm", "fs"]
    );
}

#[rstest]
#[case::unknown(Some("foo"), None, "contains unrecognized metric: [foo]")]
#[case::unknowns_sorted(
    Some("os,foo,bar"),
    None,
    "contains unrecognized metrics: [bar], [foo]"
)]
#[case::all_with_others(
    Some("os,_all"),
    None,
    "contains _all and individual metrics [os,_all]"
)]
#[case::all_with_index_metrics(
    Some("_all"),
    Some("docs"),
    "contains index metrics [docs] but all stats requested"
)]
#[case::index_metrics_without_indices(
    Some("os"),
    Some("docs,store"),
    "contains index metrics [docs,store] but indices stats not requested"
)]
fn metric_errors_are_opensearchs(
    #[case] metrics: Option<&str>,
    #[case] index_metrics: Option<&str>,
    #[case] expected: &str,
) {
    let error = selected_metrics(PATH, metrics, index_metrics).unwrap_err();
    assert_refused(&error, expected);
}

#[test]
fn index_metrics_are_those_edgewit_reports_of_the_named() {
    assert_eq!(
        selected_index_metrics(PATH, Some("store,merge,docs")).unwrap(),
        ["docs", "merge", "store"]
    );
    assert_eq!(
        selected_index_metrics(PATH, Some("_all")).unwrap(),
        edgewit_core::index_stats::SUPPORTED
    );
}

#[rstest]
#[case::unknown("foo", "contains unrecognized index metric: [foo]")]
#[case::all_among_others("docs,_all", "contains unrecognized index metric: [_all]")]
#[case::unknowns_sorted("foo,bar", "contains unrecognized index metrics: [bar], [foo]")]
fn index_metric_errors_are_opensearchs(#[case] list: &str, #[case] expected: &str) {
    let error = selected_index_metrics(PATH, Some(list)).unwrap_err();
    assert_refused(&error, expected);
}
