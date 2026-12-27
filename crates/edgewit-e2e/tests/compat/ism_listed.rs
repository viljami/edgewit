//! The ISM actions `alias`, `allocation`, `notification`, `rollup` and `transform` as OpenSearch 3.10.1 reads, shows
//! and refuses them (ADR 0305), then the conditions, `error_notification` and `change_policy` (ADR 0307). Edgewit's own tests read the same lists.
//! <https://docs.opensearch.org/3.10/im-plugin/ism/policies/#actions>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    ism::{POLICIES, put_config},
    listed::none,
};

const ACTIONS: &str = include_str!("../../../edgewit-core/src/ism/parse/actions.json");
const CONDITIONS: &str = include_str!("../../../edgewit-core/src/ism/parse/conditions.json");
const ERROR_NOTIFICATIONS: &str =
    include_str!("../../../edgewit-core/src/ism/parse/error_notifications.json");
const STATES: &str = include_str!("../../../edgewit-core/src/ism/parse/states.json");
const REQUESTS: &str = include_str!("../../../edgewit-core/src/ism/change/requests.json");
const TRANSFORMS: &str = include_str!("../../../edgewit/src/ism/transforms.json");

/// What the answer says of an error, without the place in the parser's own buffer.
pub fn told(error: &Value) -> Value {
    let text = |error: &Value| {
        let reason = error["reason"].as_str().unwrap_or_default();
        json!(reason.split("\n at [Source").next())
    };
    let mut told = json!({"type": error["type"], "reason": text(error)});
    if let Some(cause) = error.get("caused_by") {
        told["cause"] = text(cause);
    }
    if let Some(line) = error.get("line") {
        told["at"] = json!([line, error["col"]]);
    }
    told
}

/// Edgewit reads the job of a transform apart from the policy: `with_places` is false for those.
#[rstest]
#[case::actions(ACTIONS, true)]
#[case::transforms(TRANSFORMS, false)]
#[tokio::test]
async fn an_action_is_read_and_shown_as_listed(#[case] list: &str, #[case] with_places: bool) {
    let parts = ("", "\"actions\": [GIVEN], \"transitions\": []");
    let shown = "/states/0/actions/0";
    in_a_policy(list, parts, shown, with_places).await;
}

/// ADR 0307.
#[tokio::test]
async fn a_condition_is_read_and_shown_as_listed() {
    let transitions =
        "\"actions\": [], \"transitions\": [{\"state_name\": \"s\", \"conditions\": GIVEN}]";
    let shown = "/states/0/transitions/0/conditions";
    in_a_policy(CONDITIONS, ("", transitions), shown, true).await;
}

/// ADR 0369.
#[tokio::test]
async fn a_state_is_read_and_shown_as_listed() {
    in_a_policy(STATES, ("", "GIVEN"), "/states/0", true).await;
}

#[tokio::test]
async fn an_error_notification_is_read_and_shown_as_listed() {
    let parts = (
        "\"error_notification\": GIVEN, ",
        "\"actions\": [], \"transitions\": []",
    );
    in_a_policy(ERROR_NOTIFICATIONS, parts, "/error_notification", true).await;
}

/// Stores each text of `list` as `GIVEN` in the fields `parts` of a policy and its state, and compares what the policy
/// has at `shown`, or the error.
async fn in_a_policy(list: &str, parts: (&str, &str), shown: &str, with_places: bool) {
    let list: Vec<(String, Value)> = serde_json::from_str(list).unwrap();
    let (before, state) = parts;
    let mut others = Vec::new();
    for (given, mut expected) in list {
        let path = format!("{POLICIES}/{}", unique_name("ism-listed"));
        // The places are in this text.
        let body = format!(
            "{{\"policy\": {{\"description\": \"x\", {before}\"default_state\": \"s\", \"states\": \
             [{{\"name\": \"s\", {state}}}]}}}}"
        );
        let (status, answer) = put_config(&path, &body.replace("GIVEN", &given)).await;
        let mut found = if status == StatusCode::CREATED {
            let stored = ok("GET", &path, None).await;
            call("DELETE", &path, None).await;
            let mut shown = stored["policy"].pointer(shown).cloned().unwrap_or_default();
            if let Some(action) = shown.as_object_mut() {
                action.remove("retry");
            }
            shown
        } else {
            told(&answer["error"])
        };
        if !with_places {
            for told in [&mut expected, &mut found] {
                let told = told.as_object_mut().unwrap();
                told.remove("at");
                told.remove("cause");
            }
        }
        if found != expected {
            others.push(format!("{given}\n  {expected}\n  {found}"));
        }
    }
    none(&others);
}

#[tokio::test]
async fn a_change_of_policy_is_read_as_listed() {
    let (policy, index) = managed("ism-listed").await;
    let list: Vec<(String, Value)> = serde_json::from_str(REQUESTS).unwrap();
    let mut others = Vec::new();
    for (given, mut expected) in list {
        // The place counts the characters of the name.
        let body = given.replace("POLICY", &policy);
        if let Some(at) = expected.pointer_mut("/at/1").filter(|_| given != body) {
            *at =
                json!(at.as_u64().unwrap() + u64::try_from(policy.len() - "POLICY".len()).unwrap());
        }
        let path = format!("/_plugins/_ism/change_policy/{index}");
        let (status, answer) = call("POST", &path, Some(&body)).await;
        let found = if status == StatusCode::OK {
            json!({"updated": answer["updated_indices"]})
        } else {
            told(&answer["error"])
        };
        let found = place_as(found, &given, &body);
        let expected = place_as(expected, &given, &body);
        if found != expected {
            others.push(format!("{given}\n  {expected}\n  {found}"));
        }
    }
    none(&others);
    removed(&policy, &index).await;
}

/// Leaves out the place that a reason ends with when the name of the policy moved it.
fn place_as(mut told: Value, given: &str, body: &str) -> Value {
    let reason = told["reason"].as_str().unwrap_or_default();
    if given != body
        && let Some((before, _)) = reason.split_once(" at 1:")
    {
        told["reason"] = json!(before);
    }
    told
}

/// A policy that waits for nine days, and an index under it.
async fn managed(name: &str) -> (String, String) {
    let (policy, index) = (unique_name(name), unique_name(name));
    let body = json!({"policy": {"description": "x", "default_state": "a", "states": [
        {"name": "a", "actions": [], "transitions": [
            {"state_name": "b", "conditions": {"min_index_age": "9d"}}
        ]},
        {"name": "b", "actions": [], "transitions": []}
    ]}});
    let (status, _) = put_config(&format!("{POLICIES}/{policy}"), &body.to_string()).await;
    assert_eq!(status, StatusCode::CREATED);
    put_index(
        &index,
        Some(&json!({"settings": {"number_of_replicas": 0}})),
    )
    .await;
    let path = format!("/_plugins/_ism/add/{index}");
    let body = json!({"policy_id": policy}).to_string();
    let added = ok("POST", &path, Some(&body)).await;
    assert_eq!(added["updated_indices"], 1, "{added}");
    (policy, index)
}

async fn removed(policy: &str, index: &str) {
    delete_index_quietly(index).await;
    call("DELETE", &format!("{POLICIES}/{policy}"), None).await;
}

/// What the answer to `POST _plugins/_ism/{path}` says: the reasons of the indices that failed, or the error.
async fn why(path: &str, body: &str) -> Value {
    let path = format!("/_plugins/_ism/{path}");
    let body = (!body.is_empty()).then_some(body);
    let (status, answer) = call("POST", &path, body).await;
    if status == StatusCode::OK {
        assert_eq!(answer["failures"], true, "{answer}");
        return answer["failed_indices"][0]["reason"].clone();
    }
    json!([status.as_u16(), told(&answer["error"])["reason"]])
}

#[tokio::test]
async fn a_change_or_a_retry_that_cannot_be_says_why() {
    let (policy, index) = managed("ism-why").await;
    let free = unique_name("ism-free");
    put_index(&free, Some(&json!({"settings": {"number_of_replicas": 0}}))).await;
    let to = |policy: &str| json!({"policy_id": policy}).to_string();
    let nothing = json!([400, "Validation Failed: 1: no documents to get;"]);
    for (path, body, expected) in [
        (
            format!("change_policy/{index}"),
            to("nope"),
            json!([404, "Could not find policy=nope"]),
        ),
        (
            format!("change_policy/{free}"),
            to(&policy),
            json!("This index is not being managed"),
        ),
        (
            "change_policy/nope".to_owned(),
            to(&policy),
            json!([404, "no such index [nope]"]),
        ),
        (
            "change_policy/nope*".to_owned(),
            to(&policy),
            nothing.clone(),
        ),
        (
            format!("retry/{free}"),
            String::new(),
            json!("This index is not being managed."),
        ),
        (
            "retry/nope".to_owned(),
            String::new(),
            json!([404, "no such index [nope]"]),
        ),
        ("retry/nope*".to_owned(), String::new(), nothing),
    ] {
        assert_eq!(why(&path, &body).await, expected, "{path}");
    }
    delete_index_quietly(&free).await;
    removed(&policy, &index).await;
}
