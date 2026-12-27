//! `_plugins/_ml/stats` and `_plugins/_ml/profile`: what a node counts of its models, with models that nobody calls. The old
//! names of the requests for models are here too, because the counts show what they do.
//! <https://docs.opensearch.org/3.10/ml-commons-plugin/api/stats/>

use std::time::Duration;

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::unique_name,
};

const API: &str = "/_plugins/_ml";

async fn done(method: &str, path: &str, body: &Value) -> Value {
    let body = Some(body.to_string()).filter(|body| body != "null");
    ok(method, &format!("{API}{path}"), body.as_deref()).await
}

/// A model that nobody calls, registered with `request`: its id.
async fn model(request: &str) -> String {
    let body = json!({"name": unique_name("model"), "function_name": "remote", "connector": {
        "name": "c", "version": "1", "protocol": "http", "parameters": {}, "credential": {"key": "changeme"},
        "actions": [{
            "action_type": "predict", "method": "POST", "url": "https://api.openai.com/v1/x", "request_body": "{}",
        }],
    }});
    let made = done("POST", &format!("/models/{request}"), &body).await;
    made["model_id"].as_str().expect("an id").to_owned()
}

/// Waits until the model `id` is in `state`.
async fn wait(id: &str, state: &str) {
    for _ in 0..100 {
        let model = done("GET", &format!("/models/{id}"), &Value::Null).await;
        if model["model_state"] == state {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the model {id} never was {state}");
}

/// What `request` is answered, with `id` as `ID` and the only node as `NODE`. The name of a Java object is left out.
async fn shown(request: &str, id: &str, body: &Value) -> Value {
    let info = ok("GET", "/_nodes/_local/none", None).await;
    let nodes = info["nodes"].as_object().expect("nodes");
    let node = nodes.keys().next().expect("a node");
    let answer = done("GET", &request.replace("ID", id), body).await;
    let text = answer.to_string().replace(node, "NODE").replace(id, "ID");
    let mut answer: Value = serde_json::from_str(&text).expect("JSON");
    for path in ["/nodes/NODE/models/ID", "/models/ID/nodes/NODE"] {
        if let Some(model) = answer.pointer_mut(path).and_then(Value::as_object_mut) {
            model.remove("predictor");
        }
    }
    answer
}

/// All of it in the life of one model, under the old names of the requests.
#[tokio::test]
async fn a_model_is_counted_from_its_start_to_its_end() {
    let id = model("_upload").await;
    let of_model = json!({"target_stat_levels": ["model"], "models": [id]});
    let mut all = Map::new();
    let mut keep = |case: &str, answer: Value| all.insert(case.to_owned(), answer);
    keep("registered", shown("/stats", &id, &of_model).await);
    keep(
        "profile, registered",
        shown("/profile/models/ID", &id, &Value::Null).await,
    );
    done("POST", &format!("/models/{id}/_load"), &Value::Null).await;
    wait(&id, "DEPLOYED").await;
    keep("deployed", shown("/stats", &id, &of_model).await);
    let undeploy = json!({"target_stat_levels": ["action"], "algorithms": ["logistic_regression"], "models": [id], "actions": ["undeploy"]});
    keep("another action", shown("/stats", &id, &undeploy).await);
    for (case, request) in [
        ("profile", "/profile/models/ID"),
        ("profile by model", "/profile/models/ID?view=model"),
        ("profile in another view", "/profile/models/ID?view=x"),
        ("tasks", "/profile/tasks/ID"),
    ] {
        keep(case, shown(request, &id, &Value::Null).await);
    }
    for (case, body) in [
        ("a body", json!({"model_ids": [id]})),
        (
            "a body with a node",
            json!({"model_ids": [id], "node_ids": ["nope"]}),
        ),
        ("a body without anything", json!({})),
    ] {
        keep(case, shown("/profile", &id, &body).await);
    }
    keep(
        "undeploy",
        shown_post(&format!("/models/{id}/_unload"), &id, &Value::Null).await,
    );
    wait(&id, "UNDEPLOYED").await;
    keep("undeployed", shown("/stats", &id, &of_model).await);
    keep(
        "profile, undeployed",
        shown("/profile/models/ID", &id, &Value::Null).await,
    );
    keep(
        "undeploy again",
        shown_post("/models/_unload", &id, &json!({"model_ids": [id]})).await,
    );
    done("DELETE", &format!("/models/{id}"), &Value::Null).await;
    assert_json_snapshot!(Value::Object(all));
}

/// The result of an undeployment, without its node.
async fn shown_post(path: &str, id: &str, body: &Value) -> Value {
    let answer = done("POST", path, body).await;
    let nodes = answer.as_object().expect("nodes");
    let node = nodes.values().next().expect("a node");
    serde_json::from_str(&node.to_string().replace(id, "ID")).expect("JSON")
}

fn names(value: &Value) -> Vec<&String> {
    value.as_object().expect("an object").keys().collect()
}

/// Edgewit has no heap of Java.
const HEAP: &str = "ml_jvm_heap_usage";

#[tokio::test]
async fn the_cluster_and_its_nodes_have_numbers() {
    let id = model("_register").await;
    let mut found = Map::new();
    for path in [
        "/stats",
        "/stats/",
        "/stats/ml_model_count",
        "/stats/ML_TASK_INDEX_STATUS,ml_request_count",
        "/_local/stats",
        "/nope/stats",
        "/_local/stats/ml_failure_count",
        "/nope/stats/ml_failure_count",
    ] {
        let answer = done("GET", path, &Value::Null).await;
        let mut of_cluster = names(&answer);
        of_cluster.sort();
        let node = answer.get("nodes").map(|nodes| {
            let node = nodes.as_object().and_then(|nodes| nodes.values().next());
            let mut names = names(node.expect("a node"));
            names.sort();
            names.retain(|name| *name != HEAP);
            json!(names)
        });
        found.insert(path.to_owned(), json!([of_cluster, node]));
    }
    let answer = done("GET", "/stats", &Value::Null).await;
    let (_, node) = answer["nodes"]
        .as_object()
        .and_then(|nodes| nodes.iter().next())
        .expect("a node");
    for number in [
        &answer["ml_model_count"],
        &answer["ml_connector_count"],
        &node["ml_request_count"],
    ] {
        assert!(number.is_u64(), "{answer}");
    }
    assert!(node["ml_request_count"].as_u64() >= Some(1));
    assert!(
        node["algorithms"]["remote"]["register"]["ml_action_request_count"].as_u64() >= Some(1),
        "{answer}"
    );
    assert_eq!(answer["ml_model_index_status"], "green");
    done("DELETE", &format!("/models/{id}"), &Value::Null).await;
    assert_json_snapshot!(Value::Object(found));
}

#[tokio::test]
async fn what_there_is_not_is_refused() {
    let none = Value::Null;
    let mut refused = Vec::new();
    for (request, body) in [
        ("GET /stats/nope", none.clone()),
        ("GET /stats/ml_failure_count,nope", none.clone()),
        ("GET /stats?x=1", none.clone()),
        ("GET /stats", json!({"target_stat_levels": ["nope"]})),
        ("GET /stats", json!({"cluster_level_stats": ["nope"]})),
        ("GET /stats", json!({"node_level_stats": ["nope"]})),
        ("GET /stats", json!({"action_level_stats": ["nope"]})),
        ("GET /stats", json!({"actions": ["nope"]})),
        ("GET /stats", json!({"algorithms": ["nope"]})),
        ("GET /profile?x=1", none.clone()),
        ("POST /models/_unload", none.clone()),
        ("POST /models/_undeploy", none.clone()),
        ("POST /models/nope/_load", none.clone()),
    ] {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let text = Some(body.to_string()).filter(|body| body != "null");
        let (status, answer) = call(method, &format!("{API}{path}"), text.as_deref()).await;
        let error = &answer["error"];
        refused.push(json!([
            request,
            body,
            status.as_u16(),
            error["type"],
            error["reason"]
        ]));
    }
    assert_json_snapshot!(refused);
}
