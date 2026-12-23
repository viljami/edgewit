use rstest::rstest;

use super::Wanted;

#[test]
fn every_metric_is_wanted_without_a_list() {
    let wanted = Wanted::parse("/_cluster/stats", None, None).unwrap();

    assert!(wanted.metric("indices") && wanted.metric("os") && wanted.of_nodes());
    assert!(wanted.index_metric("analysis"));
}

#[test]
fn indices_alone_ask_for_nothing_of_the_nodes() {
    let wanted = Wanted::parse("/p", Some("indices"), Some("docs,shards")).unwrap();

    assert!(wanted.index_metric("docs") && !wanted.index_metric("store"));
    assert!(!wanted.of_nodes());
}

#[rstest]
#[case::unknown(Some("os,bogus"), None, "contains unrecognized metric: [bogus]")]
#[case::unknown_ones(Some("z,b"), None, "contains unrecognized metrics: [b], [z]")]
#[case::all_and_more(
    Some("_all,os"),
    None,
    "contains _all and individual metrics [_all,os]"
)]
#[case::without_indices(
    Some("os"),
    Some("docs"),
    "contains index metrics [docs] but indices stats not requested"
)]
#[case::unknown_index_metric(
    Some("indices"),
    Some("bogus"),
    "contains unrecognized index metric: [bogus]"
)]
#[case::all_and_more_index_metrics(
    Some("indices"),
    Some("_all,docs"),
    "contains _all and individual index metrics [_all,docs]"
)]
fn a_bad_list_is_refused(
    #[case] metrics: Option<&str>,
    #[case] index_metrics: Option<&str>,
    #[case] reason: &str,
) {
    let refused = Wanted::parse("/p", metrics, index_metrics).unwrap_err();

    assert_eq!(refused.reason, format!("request [/p] {reason}"));
}
