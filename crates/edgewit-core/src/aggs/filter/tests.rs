use rstest::rstest;
use serde_json::{Value, json};

use super::check_globals;
use crate::{aggs, error::IndexError, json_tree};

fn read(aggs: &Value) -> Result<Vec<aggs::Agg>, IndexError> {
    let node = json_tree::parse(&json!({"aggs": aggs}).to_string()).unwrap();
    aggs::parse(node.fields().unwrap().first().unwrap())
}

#[rstest]
#[case::filter(json!({"a": {"filter": []}}), "Expected [START_OBJECT] under [filter], but got a [START_ARRAY] in [a]")]
#[case::global(json!({"a": {"global": 1}}), "Expected [START_OBJECT] under [global], but got a [VALUE_NUMBER] in [a]")]
#[case::parameter(
    json!({"a": {"global": {"field": "n"}}}),
    "Expected [FIELD_NAME] under a [START_OBJECT], but got a [VALUE_STRING] in [a]"
)]
fn bodies_of_another_shape_are_refused(#[case] aggs: Value, #[case] reason: &str) {
    assert_eq!(read(&aggs).unwrap_err().reason, reason);
}

#[test]
fn global_goes_at_the_top_only() {
    let global = json!({"g": {"global": {}}});
    assert!(check_globals(&read(&global).unwrap()).is_ok());
    let all = json!({"match_all": {}});
    let deep = json!({"a": {"filter": all, "aggs": {"b": {"filter": all, "aggs": global}}}});
    let error = check_globals(&read(&deep).unwrap()).unwrap_err();
    assert!(
        error
            .reason
            .starts_with("Aggregation [b] cannot have a global sub-aggregation [g]."),
        "{}",
        error.reason
    );
}
