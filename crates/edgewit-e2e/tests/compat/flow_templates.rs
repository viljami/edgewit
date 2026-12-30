//! `_plugins/_flow_framework`: templates whose steps set up indices, pipelines and models.
//! <https://docs.opensearch.org/3.10/automating-configurations/api/index/>

use std::time::Duration;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{call::call, index::unique_name};

const API: &str = "/_plugins/_flow_framework/workflow";

/// What depends on the time, on other tests or on chance.
const VOLATILE: [&str; 9] = [
    "_seq_no",
    "_version",
    "_primary_term",
    "_shards",
    "took",
    "created_time",
    "last_updated_time",
    "last_provisioned_time",
    "provision_start_time",
];

fn template(nodes: &Value) -> Value {
    json!({"name": "t", "description": "d", "workflows": {"provision": {"nodes": nodes}}})
}

/// `answer` without what is volatile. Steps that do not wait for each other end in any order, so what they made is sorted.
fn steady(answer: &mut Value) {
    match answer {
        Value::Object(fields) => {
            fields.retain(|name, _| {
                !VOLATILE.contains(&name.as_str()) && name != "provision_end_time"
            });
            if let Some(Value::Array(made)) = fields.get_mut("resources_created") {
                made.sort_by_key(|made| made["workflow_step_id"].to_string());
            }
            if let Some(Value::String(kept)) = fields.get_mut("configurations")
                && let Ok(parsed) = serde_json::from_str::<Value>(kept)
            {
                *kept = parsed.to_string();
            }
            fields.values_mut().for_each(steady);
        }
        Value::Array(list) => list.iter_mut().for_each(steady),
        _ => {}
    }
}

/// Waits until a workflow can be made. The first ones on a new OpenSearch make its key for credentials, and fail when they do so at the same time.
async fn ready() {
    for _ in 0..100 {
        let noop = json!([{"id": "a", "type": "noop"}]);
        let (status, made) = call("POST", API, Some(&template(&noop).to_string())).await;
        if status == 201 {
            let id = made["workflow_id"].as_str().expect("an id");
            call("DELETE", &format!("{API}/{id}"), None).await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no workflow can be made");
}

/// Waits until OpenSearch has forgotten how the workflow `id` went, which it does after it has answered that the workflow is gone.
async fn forgotten(id: &str) {
    for _ in 0..100 {
        let (status, _) = call("GET", &format!("{API}/{id}/_status"), None).await;
        if status == 404 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The answers to requests, in which `NAME` is a new name and `ID` the workflow that the last request made.
async fn asked(requests: &[(&str, Value)]) -> Vec<Value> {
    ready().await;
    let name = unique_name("flow");
    let mut id = "ID".to_owned();
    let mut all = Vec::new();
    for (request, body) in requests {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let path = path.replace("NAME", &name).replace("ID", &id);
        let path = path.replace("FLOW", API);
        let sent = body.to_string().replace("NAME", &name).replace("ID", &id);
        let sent = (!body.is_null()).then_some(sent);
        let (status, answer) = call(method, &path, sent.as_deref()).await;
        if let (201 | 202, Some(made)) = (status.as_u16(), answer["workflow_id"].as_str()) {
            made.clone_into(&mut id);
        }
        if *request == "DELETE FLOW/ID" && status == 200 {
            forgotten(&id).await;
        }
        let text = answer.to_string().replace(&id, "ID").replace(&name, "NAME");
        let mut answer: Value = serde_json::from_str(&text).expect("JSON");
        steady(&mut answer);
        all.push(json!([request, status.as_u16(), answer]));
    }
    all
}

#[tokio::test]
async fn a_workflow_makes_and_removes_what_its_template_says() {
    let configurations =
        json!({"settings": {"index": {"number_of_shards": 1, "number_of_replicas": 0}}});
    let index = json!({"id": "i", "type": "create_index", "user_inputs": {"index_name": "NAME", "configurations": configurations}});
    let set = json!({"set": {"field": "from", "value": "${{ i.index_name }}"}});
    let pipeline = json!({"id": "p", "type": "create_ingest_pipeline", "previous_node_inputs": {"i": "index_name"},
        "user_inputs": {"pipeline_id": "NAME", "configurations": {"processors": [set]}}});
    let first = template(&json!([index, pipeline]));
    let mut second = first.clone();
    second["workflows"]["provision"]["nodes"][0]["user_inputs"]["configurations"]["settings"]["index"]
        ["number_of_replicas"] = json!(1);
    let all = asked(&[
        ("POST FLOW", first.clone()),
        ("GET FLOW/ID", Value::Null),
        ("GET FLOW/ID/_status", Value::Null),
        (
            "POST FLOW/ID/_provision?wait_for_completion_timeout=20s",
            Value::Null,
        ),
        ("GET FLOW/ID/_status?all=true", Value::Null),
        ("GET /_ingest/pipeline/NAME", Value::Null),
        ("POST FLOW/ID/_provision", Value::Null),
        ("PUT FLOW/ID", first.clone()),
        ("PUT FLOW/ID?reprovision=true", first),
        (
            "PUT FLOW/ID?reprovision=true&wait_for_completion_timeout=20s",
            second,
        ),
        ("GET /NAME/_settings/index.number_of_replicas", Value::Null),
        (
            "PUT FLOW/ID?update_fields=true",
            json!({"description": "new"}),
        ),
        ("POST FLOW/ID/_deprovision?allow_delete=NAME", Value::Null),
        ("GET /NAME", Value::Null),
        ("GET FLOW/ID/_status?all=true", Value::Null),
        ("DELETE FLOW/ID", Value::Null),
        ("GET FLOW/ID", Value::Null),
        ("GET FLOW/ID/_status", Value::Null),
        ("DELETE FLOW/ID", Value::Null),
    ])
    .await;
    let kept = |at: usize| &all[at][2];
    assert_eq!(kept(3)["state"], "COMPLETED");
    let mut shown = all.clone();
    // Of what is not there only the status is told here: an index has its own tests.
    shown[13][2] = Value::Null;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn guarded_things_stay_until_they_are_named() {
    let index = json!({"id": "i", "type": "create_index", "user_inputs": {"index_name": "NAME", "configurations": {}}});
    let all = asked(&[
        (
            "POST FLOW?provision=true&wait_for_completion_timeout=20s",
            template(&json!([index])),
        ),
        ("DELETE FLOW/ID", Value::Null),
        ("GET FLOW/ID/_status", Value::Null),
        ("POST FLOW/ID/_deprovision", Value::Null),
        ("POST FLOW/ID/_deprovision?allow_delete=NAME", Value::Null),
        ("GET FLOW/ID/_status", Value::Null),
    ])
    .await;
    assert_json_snapshot!(all);
}

#[tokio::test]
async fn a_step_that_fails_ends_the_workflow() {
    let index = |id: &str| json!({"id": id, "type": "create_index", "user_inputs": {"index_name": "NAME", "configurations": {}}});
    let pipeline = json!({"id": "p", "type": "create_ingest_pipeline",
        "user_inputs": {"pipeline_id": "NAME", "configurations": {"processors": [{"nix": {}}]}}});
    let failing = "POST FLOW?provision=true&wait_for_completion_timeout=20s";
    let all = asked(&[
        (failing, template(&json!([pipeline]))),
        ("PUT /_ingest/pipeline/NAME", json!({"processors": []})),
        ("POST FLOW", template(&json!([pipeline]))),
        (
            "POST FLOW/ID/_provision?wait_for_completion_timeout=20s",
            Value::Null,
        ),
        ("GET FLOW/ID/_status?all=true", Value::Null),
        ("POST FLOW/ID/_provision", Value::Null),
        ("POST FLOW/ID/_deprovision", Value::Null),
        ("GET FLOW/ID/_status?all=true", Value::Null),
        ("DELETE FLOW/ID", Value::Null),
        ("POST FLOW", template(&json!([index("a"), index("a")]))),
        ("DELETE /_ingest/pipeline/NAME", Value::Null),
    ])
    .await;
    assert_json_snapshot!(all);
}

#[tokio::test]
async fn templates_that_cannot_be_carried_out_are_refused() {
    let noop = |id: &str| json!({"id": id, "type": "noop"});
    let with = |nodes: Value, edges: Value| json!({"name": "t", "workflows": {"provision": {"nodes": nodes, "edges": edges}}});
    let edge = |a: &str, b: &str| json!({"source": a, "dest": b});
    let bodies = [
        Value::Null,
        json!({}),
        json!({"name": "t", "x": 1}),
        json!({"name": "t", "version": {"template": "abc"}}),
        json!({"name": "t", "workflows": {"provision": {}}}),
        template(&json!([{"id": "a"}])),
        template(&json!([{"id": "a", "type": "noop", "x": 1}])),
        template(&json!([{"id": "a", "type": "nix"}])),
        template(&json!([{"id": "a", "type": "delete_index", "user_inputs": {"index_name": "x"}}])),
        template(&json!([{"id": "a", "type": "create_index", "user_inputs": {"index_name": "x"}}])),
        template(&json!([noop("a"), noop("a")])),
        with(json!([noop("a")]), json!([edge("a", "b")])),
        with(json!([noop("a")]), json!([edge("b", "a")])),
        with(json!([noop("a")]), json!([edge("a", "a")])),
        with(json!([noop("a")]), json!([{"source": "a"}])),
        with(
            json!([noop("a"), noop("b")]),
            json!([edge("a", "b"), edge("b", "a")]),
        ),
        with(
            json!([noop("a"), noop("b"), noop("c")]),
            json!([edge("a", "b"), edge("b", "c"), edge("c", "b")]),
        ),
    ];
    let mut all = Vec::new();
    for body in bodies {
        let mut answer = asked(&[("POST FLOW", body.clone())]).await;
        all.push(json!([body, answer.remove(0)]));
    }
    assert_json_snapshot!(all);
}

#[tokio::test]
async fn parameters_that_do_not_go_together_are_refused() {
    let named = json!({"name": "t"});
    let all = asked(&[
        ("POST FLOW?provision=true&update_fields=true", named.clone()),
        ("POST FLOW?reprovision=true", named.clone()),
        ("POST FLOW?wait_for_completion_timeout=1s", named.clone()),
        ("POST FLOW?use_case=nix", Value::Null),
        ("POST FLOW?use_case=semantic_search", Value::Null),
        ("POST FLOW?use_case=semantic_search", json!([1])),
        (
            "POST FLOW?validation=none",
            template(&json!([{"id": "a", "type": "nix"}])),
        ),
        (
            "PUT FLOW/ID?reprovision=true&use_case=semantic_search",
            json!({}),
        ),
        ("PUT FLOW/ID?update_fields=true", json!({"workflows": {}})),
        ("POST FLOW/ID/_provision?a=1", json!({"a": "2"})),
        ("POST FLOW/ID/_provision", json!({"a": 2})),
        (
            "GET FLOW/_steps?workflow_step=create_index,nix",
            Value::Null,
        ),
        ("DELETE FLOW/ID", Value::Null),
        ("PUT FLOW/ID", named),
        ("GET FLOW/ID/_status", Value::Null),
        ("POST FLOW/ID/_deprovision", Value::Null),
    ])
    .await;
    assert_json_snapshot!(all);
}

#[tokio::test]
async fn templates_and_states_are_searched() {
    let one = json!({"query": {"term": {"_id": "ID"}}});
    let all = asked(&[
        ("POST FLOW", template(&json!([{"id": "a", "type": "noop"}]))),
        ("POST /_refresh", Value::Null),
        ("GET FLOW/_search", one.clone()),
        ("POST FLOW/_search", one.clone()),
        ("GET FLOW/state/_search", one.clone()),
        ("POST FLOW/state/_search", one),
        ("DELETE FLOW/ID", Value::Null),
    ])
    .await;
    assert_json_snapshot!(all[2..]);
}

#[tokio::test]
async fn steps_say_what_they_need() {
    let (_, mut steps) = call("GET", &format!("{API}/_steps"), None).await;
    // Their order is by chance in OpenSearch.
    for step in steps.as_object_mut().expect("steps").values_mut() {
        for list in ["inputs", "outputs"] {
            let list = step[list].as_array_mut().expect("a list");
            list.sort_by_key(Value::to_string);
        }
    }
    assert_json_snapshot!(steps);
}

/// Edgewit brings templates of its own: they set up the same, whatever they are called inside.
#[tokio::test]
async fn a_use_case_is_a_template() {
    let body = json!({"create_ingest_pipeline.model_id": "m", "create_index.name": "NAME"});
    let mut all = asked(&[
        ("POST FLOW?use_case=semantic_search", body),
        ("GET FLOW/ID", Value::Null),
        ("DELETE FLOW/ID", Value::Null),
    ])
    .await;
    assert_json_snapshot!(all.remove(1));
}
