use rstest::rstest;

use super::*;

fn query(text: &str) -> Vec<(String, String)> {
    let pairs = text.split('&').filter_map(|pair| pair.split_once('='));
    pairs
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

#[rstest]
#[case::nothing("", (10, false, false))]
#[case::all("size=1&sort=Workload_group&order=DESC", (1, true, true))]
#[case::most("size=100&sort=node_id&order=asc", (100, false, false))]
fn a_page_is_asked_for(#[case] asked: &str, #[case] expected: (usize, bool, bool)) {
    let page = Paging::read(&query(asked)).expect("a page");
    assert_eq!((page.size, page.by_group, page.descending), expected);
}

/// OpenSearch 3.10.1's words.
#[rstest]
#[case::none("size=0", "Invalid value for 'size'. Allowed range: 1 to 100", None)]
#[case::many("size=101", "Invalid value for 'size'. Allowed range: 1 to 100", None)]
#[case::sort(
    "sort=x",
    "Invalid value for 'sort'. Allowed: 'node_id', 'workload_group'",
    Some("Invalid sort field: x. Allowed values: workload_group, node_id")
)]
#[case::order(
    "order=x",
    "Invalid value for 'order'. Allowed: 'asc', 'desc'",
    Some("Invalid sort order: x. Allowed values: asc, desc")
)]
fn a_page_that_cannot_be_is_refused(
    #[case] asked: &str,
    #[case] reason: &str,
    #[case] cause: Option<&str>,
) {
    let refused = Paging::read(&query(asked)).expect_err("a refusal").body();
    let error = &refused["error"];
    assert_eq!(
        (&error["type"], &refused["status"]),
        (&json!("parse_exception"), &json!(400))
    );
    assert_eq!(error["reason"], reason);
    assert_eq!(error["caused_by"]["reason"].as_str(), cause);
}

fn counts(ids: &[&str]) -> BTreeMap<String, Counts> {
    let ids = ids.iter();
    ids.map(|id| ((*id).to_owned(), Counts::default()))
        .collect()
}

#[rstest]
#[case::every(None, Ok(vec!["a", "b"]))]
#[case::all(Some("a,_all,x"), Ok(vec!["a", "b"]))]
#[case::empty(Some(" ,"), Ok(vec!["a", "b"]))]
#[case::one(Some("b"), Ok(vec!["b"]))]
#[case::two(Some("b, a"), Ok(vec!["a", "b"]))]
#[case::missing(Some("a,x"), Err("WorkloadGroup with id x does not exist"))]
fn the_named_groups_are_shown(
    #[case] groups: Option<&str>,
    #[case] expected: Result<Vec<&str>, &str>,
) {
    let shown = only(counts(&["a", "b"]), groups);
    let expected = expected.map(|ids| counts(&ids));
    let expected = expected
        .map_err(|reason| json!({"type": "resource_not_found_exception", "reason": reason}));
    assert_eq!(shown, expected);
}

#[test]
fn a_node_that_fails_is_named() {
    let answers = vec![
        ("n1".to_owned(), Ok(counts(&["a"]))),
        ("n2".to_owned(), Err(json!("why"))),
    ];
    let failure = json!({
        "type": "failed_node_exception", "reason": "Failed node [n2]", "node_id": "n2", "caused_by": "why",
    });
    let used = json!({"current_usage": 0.0, "cancellations": 0, "rejections": 0});
    let of_a = json!({
        "total_completions": 0, "total_rejections": 0, "total_cancellations": 0, "total_throttled": 0,
        "total_would_throttle": 0, "cpu": used, "memory": used,
    });
    let expected = json!({
        "_nodes": {"total": 2, "successful": 1, "failed": 1, "failures": [failure]},
        "cluster_name": "c",
        "n1": {"workload_groups": {"a": of_a}},
    });
    assert_eq!(body("c", answers), expected);
}
