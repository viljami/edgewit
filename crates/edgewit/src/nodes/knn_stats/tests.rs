use rstest::rstest;
use serde_json::json;

use super::*;
use crate::vector_models::Trainer;

const PATH: &str = "/_plugins/_knn/stats/x";

fn asked(stats: Option<&str>) -> Result<Option<Vec<&str>>, String> {
    names(stats, PATH, |name| ["a", "b"].contains(&name)).map_err(|error| {
        let error = OpenSearchError::from(error);
        error.said().1.to_owned()
    })
}

#[rstest]
#[case::none(None, None)]
#[case::all(Some("_all"), None)]
#[case::one(Some("a"), Some(vec!["a"]))]
#[case::two(Some("b,a"), Some(vec!["b", "a"]))]
fn names_are_a_comma_list(#[case] stats: Option<&str>, #[case] expected: Option<Vec<&str>>) {
    assert_eq!(asked(stats), Ok(expected));
}

#[rstest]
#[case::unknown(
    "a,c",
    "request [/_plugins/_knn/stats/x] contains unrecognized stat: [c]"
)]
#[case::several(
    "c,d",
    "request [/_plugins/_knn/stats/x] contains unrecognized stats: [c], [d]"
)]
#[case::all_beside_a_name(
    "_all,a",
    "Request /_plugins/_knn/stats/x contains _all and individual stats"
)]
fn wrong_names_are_refused(#[case] stats: &str, #[case] why: &str) {
    let refused = asked(Some(stats)).unwrap_err();
    assert!(refused.contains(why), "{refused}");
}

#[test]
fn every_count_replaces_a_zero_of_the_table() {
    let table: Map<String, Value> = serde_json::from_str(OF_NODES).unwrap();
    for (name, _) in usage::NODE.shown() {
        assert_eq!(table.get(name), Some(&json!(0)), "{name}");
    }
    for (name, _) in Trainer::default().shown() {
        assert_eq!(table.get(name), Some(&json!(0)), "{name}");
    }
}
