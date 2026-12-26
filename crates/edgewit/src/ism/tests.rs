use rstest::rstest;
use serde_json::{Value, json};

use super::{ActionKind, read};

/// Transform actions of a policy with OpenSearch 3.10.1's answer: how the policy shows them, or the error.
/// The compat tests ask OpenSearch the same list again.
const LIST: &str = include_str!("transforms.json");

#[test]
fn a_transform_is_read_as_listed() {
    let list: Vec<(String, Value)> = serde_json::from_str(LIST).unwrap();
    let mut others = Vec::new();
    for (action, expected) in &list {
        let policy = format!(
            "{{\"policy\": {{\"description\": \"x\", \"default_state\": \"s\", \"states\": [{{\"name\": \"s\", \
             \"actions\": [{action}], \"transitions\": []}}]}}}}"
        );
        let found = match read("p", policy.as_bytes()) {
            Ok(policy) => match &policy.states[0].actions[0].kind {
                ActionKind::Transform(job) => json!({"transform": {"ism_transform": job}}),
                other => panic!("no transform: {other:?}"),
            },
            Err(error) => {
                let (kind, reason) = error.said();
                json!({"type": kind, "reason": reason})
            }
        };
        let mut expected = expected.clone();
        for place in ["at", "cause"] {
            expected.as_object_mut().unwrap().remove(place);
        }
        if found != expected {
            others.push(format!("{action}\n  {expected}\n  {found}"));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// OpenSearch 3.10.1 stores such a policy too, but then answers every `GET` of it with a `null_pointer_exception`.
#[test]
fn a_transform_that_only_groups_is_shown_without_aggregations() {
    let policy = json!({"policy": {"description": "x", "default_state": "s", "states": [{
        "name": "s", "transitions": [], "actions": [{"transform": {"ism_transform": {
            "description": "d", "target_index": "t", "page_size": 10,
            "groups": [{"terms": {"source_field": "k"}}]
        }}}]
    }]}});
    let policy = read("p", policy.to_string().as_bytes()).unwrap();
    let ActionKind::Transform(job) = &policy.states[0].actions[0].kind else {
        panic!("no transform");
    };
    assert_eq!(job["aggregations"], json!({}));
}

/// OpenSearch refuses them too, with the text of another parser.
#[rstest]
#[case("aggregations", json!([]), "Unknown key for a START_ARRAY in [aggregations].")]
#[case("data_selection_query", json!(null), "Unknown key for a VALUE_NULL in [query].")]
fn a_transform_with_no_object_is_refused(
    #[case] key: &str,
    #[case] value: Value,
    #[case] text: &str,
) {
    let mut job = json!({
        "description": "d", "target_index": "t", "page_size": 10,
        "groups": [{"terms": {"source_field": "k"}}]
    });
    job[key] = value;
    let policy = json!({"policy": {"description": "x", "default_state": "s", "states": [{
        "name": "s", "transitions": [], "actions": [{"transform": {"ism_transform": job}}]
    }]}});
    let error = read("p", policy.to_string().as_bytes()).unwrap_err();
    assert_eq!(error.said(), ("parsing_exception", text));
}
