use rstest::rstest;
use serde_json::{Value, json};

use crate::{error::IndexError, ism::Policy};

/// Actions of a policy with OpenSearch 3.10.1's answer: how the policy shows them, or the error with its cause and place.
/// The compat tests ask OpenSearch the same list again.
const LIST: &str = include_str!("actions.json");

/// The policy of an action, as the list was asked: the places are in this text.
fn policy(action: &str) -> String {
    format!(
        "{{\"policy\": {{\"description\": \"x\", \"default_state\": \"s\", \"states\": [{{\"name\": \"s\", \
         \"actions\": [{action}], \"transitions\": []}}]}}}}"
    )
}

pub(in crate::ism) fn told(error: &IndexError) -> Value {
    let mut told = json!({"type": error.kind.as_str(), "reason": error.reason});
    let detail = error.detail.as_deref();
    if let Some(cause) =
        detail.and_then(|detail| detail.caused_by.as_ref().or(detail.cause.as_ref()))
    {
        told["cause"] = json!(cause.reason);
    }
    if let Some(at) = detail.and_then(|detail| detail.position) {
        told["at"] = json!([at.line, at.col]);
    }
    told
}

#[test]
fn an_action_is_read_as_listed() {
    let list: Vec<(String, Value)> = serde_json::from_str(LIST).unwrap();
    let mut others = Vec::new();
    for (action, expected) in &list {
        let found = match Policy::parse("p", policy(action).as_bytes(), 0) {
            Ok(policy) => {
                let mut shown = policy.states[0].actions[0].render();
                shown.as_object_mut().unwrap().remove("retry");
                shown
            }
            Err(error) => told(&error),
        };
        if found != *expected {
            others.push(format!("{action}\n  {expected}\n  {found}"));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// OpenSearch takes both; Edgewit's rollup jobs have neither.
#[rstest]
#[case("routing_field", r#""host""#)]
#[case("target_index_settings", "{}")]
fn a_rollup_says_what_edgewit_does_not_support(#[case] key: &str, #[case] value: &str) {
    let action = format!("{{\"rollup\": {{\"ism_rollup\": {{\"{key}\": {value}}}}}}}");
    let error = Policy::parse("p", policy(&action).as_bytes(), 0).unwrap_err();
    let text = format!("Edgewit does not support [{key}] in a rollup job");
    assert_eq!(error.reason, text);
}

/// OpenSearch passes over it, and then misses the `count`.
#[test]
fn an_unknown_name_in_a_retry_is_refused() {
    let action = r#"{"retry": {"count": 1, "tries": 2}, "delete": {}}"#;
    let error = Policy::parse("p", policy(action).as_bytes(), 0).unwrap_err();
    assert_eq!(error.reason, "Invalid field: [tries] found in ActionRetry.");
}

/// Edgewit's own condition.
#[test]
fn a_total_size_is_more_than_nothing() {
    let transition =
        r#""transitions": [{"state_name": "s", "conditions": {"max_total_size": "0b"}}]"#;
    let policy = policy(r#"{"delete": {}}"#).replace(r#""transitions": []"#, transition);
    let error = Policy::parse("p", policy.as_bytes(), 0).unwrap_err();
    assert_eq!(
        error.reason,
        "Transition total size condition must be greater than 0"
    );
}

/// States with OpenSearch 3.10.1's answers, as in [`LIST`].
#[test]
fn a_state_is_read_as_listed() {
    let list: Vec<(String, Value)> = serde_json::from_str(include_str!("states.json")).unwrap();
    let mut others = Vec::new();
    for (given, expected) in &list {
        let policy = format!(
            "{{\"policy\": {{\"description\": \"x\", \"default_state\": \"s\", \"states\": \
             [{{\"name\": \"s\", {given}}}]}}}}"
        );
        let found = match Policy::parse("p", policy.as_bytes(), 0) {
            Ok(policy) => policy.render(1)["states"][0].clone(),
            Err(error) => told(&error),
        };
        if found != *expected {
            others.push(format!("{given}\n  {expected}\n  {found}"));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// Conditions of a transition and `error_notification` with OpenSearch 3.10.1's answers, as in [`LIST`].
#[rstest]
#[case(include_str!("conditions.json"), "", ", \"transitions\": [{\"state_name\": \"s\", \"conditions\": GIVEN}]")]
#[case(include_str!("error_notifications.json"), "\"error_notification\": GIVEN, ", ", \"transitions\": []")]
fn the_rest_of_a_policy_is_read_as_listed(
    #[case] list: &str,
    #[case] before: &str,
    #[case] after: &str,
) {
    let list: Vec<(String, Value)> = serde_json::from_str(list).unwrap();
    let mut others = Vec::new();
    for (given, expected) in &list {
        let policy = format!(
            "{{\"policy\": {{\"description\": \"x\", {before}\"default_state\": \"s\", \"states\": \
             [{{\"name\": \"s\", \"actions\": []{after}}}]}}}}"
        );
        let policy = policy.replace("GIVEN", given);
        let found = match Policy::parse("p", policy.as_bytes(), 0) {
            Ok(policy) => {
                let shown = policy.render(1);
                match &shown["states"][0]["transitions"][0] {
                    Value::Null => shown["error_notification"].clone(),
                    transition => transition["conditions"].clone(),
                }
            }
            Err(error) => told(&error),
        };
        if found != *expected {
            others.push(format!("{given}\n  {expected}\n  {found}"));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}
