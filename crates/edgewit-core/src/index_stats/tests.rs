use super::metrics;

#[test]
fn metrics_are_every_supported_one_or_those_named() {
    assert_eq!(
        metrics("/_stats", None).unwrap(),
        ["docs", "store", "indexing", "search", "refresh"]
    );
    assert_eq!(metrics("/_stats/_all", Some("_all")).unwrap().len(), 5);
    assert_eq!(
        metrics("/_stats/store,docs", Some("store,docs")).unwrap(),
        ["docs", "store"]
    );
    assert!(metrics("/_stats/merge", Some("merge")).unwrap().is_empty());
    assert_eq!(
        metrics("/_stats/a,b", Some("a,b")).unwrap_err().reason,
        "request [/_stats/a,b] contains unrecognized metrics: [a, b]"
    );
}
