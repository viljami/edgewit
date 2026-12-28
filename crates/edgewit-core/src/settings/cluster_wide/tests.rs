use std::time::Duration;

use rstest::rstest;
use serde_json::{Value, json};

use super::Defaults;

fn defaults(replicas: i32, shortest: u64) -> Defaults {
    Defaults {
        replicas,
        shortest_refresh: Duration::from_millis(shortest),
        ..Defaults::default()
    }
}

#[rstest]
#[case::left_out(2, json!({}), Some("2"))]
#[case::none(0, json!({"index": {"number_of_shards": 2}}), Some("0"))]
#[case::the_usual_number(1, json!({}), None)]
#[case::said(2, json!({"number_of_replicas": 1}), None)]
#[case::said_in_full(2, json!({"index.number_of_replicas": 0}), None)]
#[case::by_the_data_nodes(2, json!({"auto_expand_replicas": "0-1"}), None)]
#[case::not_by_the_data_nodes(2, json!({"auto_expand_replicas": false}), Some("2"))]
#[case::refused_later(-1, json!({}), Some("-1"))]
fn an_index_gets_the_replicas_of_the_cluster(
    #[case] replicas: i32,
    #[case] settings: Value,
    #[case] expected: Option<&str>,
) {
    let found = defaults(replicas, 0).replicas_beside(&settings);
    assert_eq!(found.as_deref(), expected);
}

#[rstest]
#[case::shorter("2s", Some("[2s]"))]
#[case::a_little_shorter("2999ms", Some("[2.9s]"))]
#[case::always("0", Some("[0s]"))]
#[case::as_short("3s", None)]
#[case::longer("1m", None)]
#[case::never("-1", None)]
#[case::unreadable("x", None)]
fn a_refresh_interval_is_as_long_as_the_cluster_says(
    #[case] interval: &str,
    #[case] shown: Option<&str>,
) {
    let settings = [(
        "index.refresh_interval".to_owned(),
        Some(interval.to_owned()),
    )];
    let refused = defaults(1, 3000).check_refresh(&settings).err();
    let expected = shown.map(|shown| {
        format!(
            "invalid index.refresh_interval {shown}: cannot be smaller than cluster.minimum.index.refresh_interval [3s]"
        )
    });
    assert_eq!(refused.map(|error| error.reason.clone()), expected);
}

#[test]
fn settings_without_an_interval_ask_for_none() {
    let reset = [("index.refresh_interval".to_owned(), None)];
    assert!(defaults(1, 3000).check_refresh(&reset).is_ok());
    let other = [("index.number_of_replicas".to_owned(), Some("0".to_owned()))];
    assert!(defaults(1, 3000).check_refresh(&other).is_ok());
}
