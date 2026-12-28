//! What the tests of the top searches share.

use rstest::rstest;
use serde_json::json;

use super::{
    Asked, Ended,
    cost::Usage,
    record::{Cost, Record, Who},
};

/// A search of `a` and `b*` that took `latency` and cost `usages`.
pub(super) fn record(latency: u64, usages: Vec<Usage>) -> Record {
    let asked = Asked::count("a,b*", &r#"{ "size": 1 }"#.into());
    let answer = json!({"_shards": {"total": 3}});
    let who = Who {
        node: "n".to_owned(),
        group: "g".to_owned(),
        ..Who::default()
    };
    Record::new(
        (&asked, Some("n:7")),
        who,
        (Cost::new(latency, usages), Ended::Answered(&answer)),
        100,
    )
}

#[rstest]
#[case::plain(
    "a,b",
    false,
    None,
    "indices[a,b], search_type[QUERY_THEN_FETCH], source[{\"size\":1}]"
)]
#[case::all(
    "",
    true,
    Some("1m"),
    "indices[], search_type[DFS_QUERY_THEN_FETCH], scroll[1m], source[{\"size\":1}]"
)]
fn a_search_describes_itself(
    #[case] indices: &str,
    #[case] dfs: bool,
    #[case] keep: Option<&str>,
    #[case] expected: &str,
) {
    let mut asked = Asked::count(indices, &r#"{ "size": 1 }"#.into()).scrolled(keep);
    asked.dfs = dfs;
    assert_eq!(asked.description(), expected);
}
