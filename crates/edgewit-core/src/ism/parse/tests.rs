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

/// The alias would not be hidden, so the policy says it at once and not when the action runs.
#[test]
fn a_hidden_alias_is_refused_with_the_policy() {
    let action = r#"{"alias": {"actions": [{"add": {"alias": "a", "is_hidden": true}}]}}"#;
    let error = Policy::parse("p", policy(action).as_bytes(), 0).unwrap_err();
    assert!(error.reason.contains("is_hidden"), "{}", error.reason);
}

/// OpenSearch refuses both; stored policies of Edgewit may have them.
#[rstest]
#[case("null", 0)]
#[case(r#"{"close": {}}"#, 1)]
fn actions_may_be_no_list(#[case] actions: &str, #[case] count: usize) {
    let policy = format!(
        "{{\"policy\": {{\"description\": \"x\", \"default_state\": \"s\", \
         \"states\": [{{\"name\": \"s\", \"actions\": {actions}}}]}}}}"
    );
    let policy = Policy::parse("p", policy.as_bytes(), 0).unwrap();
    assert_eq!(policy.states[0].actions.len(), count);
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
