//! What a policy would do next with indices, without doing it (ADR 0307). Edgewit's own tests read the same list.
//! <https://docs.opensearch.org/3.10/im-plugin/ism/api/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index},
    ism::{POLICIES, put_config},
    ism_listed::told,
    listed::none,
};

const REQUESTS: &str = include_str!("../../../edgewit-core/src/ism/run/simulate/requests.json");

/// Leaves out what depends on the time and the files, and the order in which a pattern finds indices.
fn masked(mut answer: Value) -> Value {
    let results = answer.get_mut("simulate_results");
    let Some(results) = results.and_then(Value::as_array_mut) else {
        return answer;
    };
    results.sort_by_key(|result| result["index_name"].to_string());
    for result in results {
        if result["index_uuid"].is_string() {
            result["index_uuid"] = json!("…");
        }
        let found = result.get_mut("transition_evaluation");
        for found in found.and_then(Value::as_array_mut).into_iter().flatten() {
            let kind = found["condition_type"].as_str().unwrap_or_default();
            if kind == "cron" {
                let required = found["required_value"].as_str().unwrap_or_default();
                found["required_value"] = json!(required.get(..13));
            } else if !["min_index_age", "min_size"].contains(&kind) {
                continue;
            }
            found["current_value"] = json!("…");
        }
    }
    answer
}

#[tokio::test]
async fn a_simulation_answers_as_listed() {
    // The names are in the list, and their lengths in its places.
    let policy = format!("{POLICIES}/zs-policy");
    for index in ["zs-docs", "zs-free"] {
        delete_index_quietly(index).await;
    }
    call("DELETE", &policy, None).await;
    let settings = json!({"number_of_replicas": 0});
    let body = json!({"settings": settings, "aliases": {"zs-alias": {}}});
    put_index("zs-docs", Some(&body)).await;
    put_index("zs-free", Some(&json!({"settings": settings}))).await;
    let (status, _) = call("POST", "/zs-docs/_doc?refresh=true", Some("{\"a\": 1}")).await;
    assert_eq!(status, StatusCode::CREATED);
    let transitions = json!([{"state_name": "b", "conditions": {"min_index_age": "9d"}}]);
    let two = json!([{"name": "a", "actions": [], "transitions": transitions},
        {"name": "b", "actions": [], "transitions": []}]);
    let body = json!({"policy": {"description": "x", "default_state": "a", "states": two}});
    let (status, _) = put_config(&policy, &body.to_string()).await;
    assert_eq!(status, StatusCode::CREATED);

    let list: Vec<(String, Value)> = serde_json::from_str(REQUESTS).unwrap();
    let mut others = Vec::new();
    for (body, expected) in list {
        let given = (!body.is_empty()).then_some(body.as_str());
        let (status, answer) = call("POST", "/_plugins/_ism/simulate", given).await;
        let found = if status == StatusCode::OK {
            masked(answer)
        } else {
            told(&answer["error"])
        };
        let expected = masked(expected);
        if found != expected {
            others.push(format!("{body}\n  {expected}\n  {found}"));
        }
    }
    none(&others);
    // It changed nothing.
    let explained = ok("GET", "/_plugins/_ism/explain/zs-docs", None).await;
    assert_eq!(explained["total_managed_indices"], 0, "{explained}");
    for index in ["zs-docs", "zs-free"] {
        delete_index_quietly(index).await;
    }
    call("DELETE", &policy, None).await;
}
