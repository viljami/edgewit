//! Which entries a filtered `explain` keeps. The compatibility tests send the same list to OpenSearch 3.10.1.

use rstest::rstest;
use serde_json::{Value, json};

use super::Filter;
use crate::ism::parse::tests::told;

/// The entry of an index in the state `hot`, whose action `transition` has not failed.
fn entry() -> Value {
    json!({
        "policy_seq_no": 1,
        "state": {"name": "hot"},
        "action": {"name": "transition", "failed": false},
        "retry_info": {"failed": false}
    })
}

/// What an explain of `ID-a` under `ID-p`, `ID-b` under `ID-q` and `ID-c` without a policy shows.
fn explained(filter: &Filter) -> Value {
    let mut shown = json!({"ID-c": null, "total": 0});
    for (index, policy) in [("ID-a", "ID-p"), ("ID-b", "ID-q")] {
        if filter.keeps(&entry()) {
            let asked = filter.asks_for(policy);
            shown[index] = asked.then_some(policy).into();
            shown["total"] = json!(shown["total"].as_i64().unwrap() + i64::from(asked));
        }
    }
    shown
}

#[test]
fn a_filter_is_read_as_listed() {
    let cases: Vec<(String, Value)> = serde_json::from_str(include_str!("requests.json")).unwrap();
    let mut wrong = Vec::new();
    for (body, expected) in cases {
        let read = Filter::parse(body.as_bytes());
        let got = read.map_or_else(|error| told(&error), |filter| explained(&filter));
        if got != expected {
            wrong.push(json!({"body": body, "got": got, "expected": expected}));
        }
    }
    assert!(wrong.is_empty(), "{:#}", Value::Array(wrong));
}

#[rstest]
#[case::not_started(json!({"policy_seq_no": null}), true)]
#[case::failed_action(json!({"policy_seq_no": 1, "action": {"failed": true}, "retry_info": {"failed": false}}), true)]
#[case::failed_run(json!({"policy_seq_no": 1, "action": {"failed": false}, "retry_info": {"failed": true}}), true)]
#[case::no_failure(entry(), false)]
fn a_failure_is_one_of_the_action_or_of_the_run(#[case] shown: Value, #[case] kept: bool) {
    let filter = Filter::parse(br#"{"filter": {"failed": true}}"#).unwrap();
    assert_eq!(filter.keeps(&shown), kept);
}
