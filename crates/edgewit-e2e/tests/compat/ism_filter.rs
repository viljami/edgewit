//! `POST _plugins/_ism/explain` with a filter, and the ISM requests that name no index or policy. Edgewit's own tests
//! read the same list of filters.
//! <https://docs.opensearch.org/3.10/im-plugin/ism/api/#explain-index>

use std::time::Duration;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    ism::{POLICIES, put_config},
    ism_listed::told,
    listed::none,
};

const FILTERS: &str = include_str!("../../../edgewit-core/src/ism/filter/requests.json");

/// The policy of each index in `answer`, an explain, and how many are managed.
fn policies(answer: &Value) -> Value {
    let shown = answer.as_object().unwrap().iter();
    let shown = shown.map(|(name, entry)| {
        if name == "total_managed_indices" {
            ("total".to_owned(), entry.clone())
        } else {
            (name.clone(), entry["policy_id"].clone())
        }
    });
    Value::Object(shown.collect::<Map<_, _>>())
}

/// Whether the answer to `body` depends on how far the policies have run, which takes OpenSearch minutes. Edgewit's own
/// tests have those.
fn waits_for_a_run(body: &str, expected: &Value) -> bool {
    let of_a_run = ["state", "action_type", "failed"];
    expected.get("total").is_some() && of_a_run.iter().any(|name| body.contains(name))
}

#[tokio::test]
async fn a_filtered_explain_answers_as_listed() {
    let id = unique_name("ism-filter");
    let body = json!({"policy": {"description": "x", "default_state": "hot", "states": [
        {"name": "hot", "actions": [], "transitions": [
            {"state_name": "cold", "conditions": {"min_index_age": "300d"}}
        ]},
        {"name": "cold", "actions": [], "transitions": []}
    ]}});
    for policy in ["p", "q"] {
        let (status, _) = put_config(&format!("{POLICIES}/{id}-{policy}"), &body.to_string()).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let settings = json!({"settings": {"number_of_replicas": 0}});
    for (index, policy) in [("a", Some("p")), ("b", Some("q")), ("c", None)] {
        put_index(&format!("{id}-{index}"), Some(&settings)).await;
        if let Some(policy) = policy {
            let body = json!({"policy_id": format!("{id}-{policy}")}).to_string();
            let path = format!("/_plugins/_ism/add/{id}-{index}");
            assert_eq!(ok("POST", &path, Some(&body)).await["updated_indices"], 1);
        }
    }
    let path = format!("/_plugins/_ism/explain/{id}-*");
    // OpenSearch finds its jobs by a search, which sees them after a refresh.
    for _ in 0..50 {
        if ok("GET", &path, None).await["total_managed_indices"] == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    let mut others = Vec::new();
    let list: Vec<(String, Value)> = serde_json::from_str(FILTERS).unwrap();
    let list = list.into_iter();
    for (body, expected) in list.filter(|(body, expected)| !waits_for_a_run(body, expected)) {
        let sent = body.replace("ID", &id);
        let sent = (!sent.is_empty()).then_some(sent.as_str());
        let (status, answer) = call("POST", &path, sent).await;
        let found = if status == StatusCode::OK {
            policies(&answer)
        } else {
            told(&answer["error"])
        };
        let found = found.to_string().replace(&id, "ID");
        let found: Value = serde_json::from_str(&found).unwrap();
        if found != expected {
            others.push(format!("{body}\n  {expected}\n  {found}"));
        }
    }
    for index in ["a", "b", "c"] {
        delete_index_quietly(&format!("{id}-{index}")).await;
    }
    for policy in ["p", "q"] {
        call("DELETE", &format!("{POLICIES}/{id}-{policy}"), None).await;
    }
    none(&others);
}

#[rstest]
#[case::add("POST", "add", "Missing indices")]
#[case::change_policy("POST", "change_policy", "Missing index")]
#[case::remove("POST", "remove", "Missing indices")]
#[case::retry("POST", "retry", "Missing indices")]
#[case::policy("PUT", "policies", "Missing policy ID")]
#[tokio::test]
async fn a_request_without_a_name_says_what_is_missing(
    #[case] method: &str,
    #[case] path: &str,
    #[case] reason: &str,
    #[values("", "{}", "x")] body: &str,
) {
    let path = format!("/_plugins/_ism/{path}");
    let body = (!body.is_empty()).then_some(body);
    let (status, answer) = call(method, &path, body).await;
    let expected = json!({"type": "illegal_argument_exception", "reason": reason});
    assert_eq!(
        (status, told(&answer["error"])),
        (StatusCode::BAD_REQUEST, expected)
    );
}
