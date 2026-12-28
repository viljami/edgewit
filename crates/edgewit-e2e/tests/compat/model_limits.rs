//! `_plugins/_ml/controllers`: how often models are called, and what is refused of models that come in chunks and of answers
//! that are streamed. The HTTP of OpenSearch streams only with another transport than its usual one, so nothing here does.
//! <https://docs.opensearch.org/3.10/ml-commons-plugin/api/controller-apis/index/>

use std::time::Duration;

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::unique_name,
};

const API: &str = "/_plugins/_ml";

const COUNTS: [&str; 4] = ["_seq_no", "_version", "_shards", "_primary_term"];

/// A model that nobody can call: its id.
async fn model() -> String {
    let body = json!({"name": unique_name("limited"), "function_name": "remote", "connector": {
        "name": "c", "version": "1", "protocol": "http", "parameters": {}, "credential": {"key": "changeme"},
        "actions": [{
            "action_type": "predict", "method": "POST", "url": "https://api.openai.com/v1/x", "request_body": "{}",
        }],
    }});
    let path = format!("{API}/models/_register");
    let made = ok("POST", &path, Some(&body.to_string())).await;
    made["model_id"].as_str().expect("an id").to_owned()
}

/// What `request` is answered, with `id` as `ID`; of an error its type and its reason.
async fn shown(request: &str, id: &str, body: &Value) -> Value {
    let (method, path) = request.split_once(' ').expect("a method and a path");
    let body = Some(body.to_string()).filter(|body| body != "null");
    let path = format!("{API}{}", path.replace("ID", id));
    let (status, answer) = call(method, &path, body.as_deref()).await;
    let text = answer.to_string().replace(id, "ID");
    let answer: Value = serde_json::from_str(&text).expect("JSON");
    let error = &answer["error"];
    if error.is_null() {
        return json!([status.as_u16(), answer]);
    }
    json!([status.as_u16(), error["type"], error["reason"]])
}

/// The answers to requests for one model, by request and body.
async fn asked(id: &str, requests: &[(&str, Value)]) -> Vec<Value> {
    let mut all = Vec::new();
    for (request, body) in requests {
        all.push(json!([request, body, shown(request, id, body).await]));
    }
    all
}

#[tokio::test]
async fn a_controller_is_made_changed_and_removed() {
    let id = model().await;
    let one = |user: &str, limit: Value| json!({"user_rate_limiter": {user: limit}});
    let requests = [
        (
            "POST /controllers/ID",
            one("ada", json!({"limit": "2", "unit": "MINUTES"})),
        ),
        ("GET /controllers/ID", Value::Null),
        (
            "POST /controllers/ID",
            one("bob", json!({"limit": 3, "unit": "DAYS"})),
        ),
        ("PUT /controllers/ID", one("bob", json!({"limit": "4"}))),
        (
            "PUT /controllers/ID",
            one("cy", json!({"limit": "1.5", "unit": "HOURS"})),
        ),
        ("GET /controllers/ID", Value::Null),
        ("DELETE /controllers/ID", Value::Null),
        ("GET /controllers/ID", Value::Null),
        ("DELETE /controllers/ID", Value::Null),
    ];
    let mut all = asked(&id, &requests).await;
    for answer in &mut all {
        // How often the index was written depends on other tests.
        if let Some(fields) = answer.pointer_mut("/2/1").and_then(Value::as_object_mut) {
            fields.retain(|name, _| !COUNTS.contains(&name.as_str()));
        }
    }
    assert_json_snapshot!(all);
}

#[tokio::test]
async fn a_model_has_a_limit_of_its_own() {
    let id = model().await;
    let path = format!("{API}/models/{id}");
    let mut seen = Map::new();
    let mut see = async |case: &str, enabled: Value| {
        let mut model = ok("GET", &path, None).await;
        // The model hears of its controller after the answer.
        for _ in 0..100 {
            if model["is_controller_enabled"] == enabled {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            model = ok("GET", &path, None).await;
        }
        let shown = json!([model["rate_limiter"], model["is_controller_enabled"]]);
        seen.insert(case.to_owned(), shown);
    };
    see("without", Value::Null).await;
    let limit = json!({"rate_limiter": {"limit": "2", "unit": "HOURS"}});
    ok("PUT", &path, Some(&limit.to_string())).await;
    see("limited", Value::Null).await;
    let limit = json!({"rate_limiter": {"limit": "5"}});
    ok("PUT", &path, Some(&limit.to_string())).await;
    see("changed", Value::Null).await;
    let controller = format!("{API}/controllers/{id}");
    let users = json!({"user_rate_limiter": {"ada": {"limit": "1", "unit": "DAYS"}}});
    ok("POST", &controller, Some(&users.to_string())).await;
    see("with a controller", json!(true)).await;
    ok("DELETE", &controller, None).await;
    see("without its controller", json!(false)).await;
    assert_json_snapshot!(Value::Object(seen));
}

#[tokio::test]
async fn limits_that_cannot_be_used_are_refused() {
    let id = model().await;
    let users = |limit: Value| json!({"user_rate_limiter": {"ada": limit}});
    let requests = [
        ("POST /controllers/ID", Value::Null),
        ("PUT /controllers/ID", Value::Null),
        ("PUT /controllers/ID", users(json!({"limit": "1"}))),
        ("POST /controllers/ID", users(json!({"limit": "-1"}))),
        ("POST /controllers/ID", users(json!({"limit": "x"}))),
        (
            "POST /controllers/ID",
            users(json!({"limit": "1", "unit": "NOPE"})),
        ),
        (
            "POST /controllers/nope",
            users(json!({"limit": "1", "unit": "DAYS"})),
        ),
        (
            "PUT /controllers/nope",
            users(json!({"limit": "1", "unit": "DAYS"})),
        ),
        ("GET /controllers/ID?x=1", Value::Null),
    ];
    assert_json_snapshot!(asked(&id, &requests).await);
}

#[tokio::test]
async fn what_is_missing_of_a_model_in_chunks_is_named() {
    let on =
        json!({"persistent": {"plugins.ml_commons.allow_registering_model_via_local_file": true}});
    ok("PUT", "/_cluster/settings", Some(&on.to_string())).await;
    let whole = json!({
        "name": "m", "version": "1", "model_format": "TORCH_SCRIPT", "model_content_hash_value": "ab",
        "total_chunks": 2, "model_config": {
            "model_type": "bert", "embedding_dimension": 2, "framework_type": "sentence_transformers",
        },
    });
    let without = |name: &str| {
        let mut body = whole.clone();
        body.as_object_mut().expect("an object").remove(name);
        body
    };
    let requests = [
        ("POST /models/_register_meta", Value::Null),
        ("POST /models/meta", without("name")),
        ("POST /models/_register_meta", without("model_format")),
        (
            "POST /models/_register_meta",
            without("model_content_hash_value"),
        ),
        ("POST /models/_register_meta", without("model_config")),
        ("POST /models/_register_meta", without("total_chunks")),
        ("POST /models/nope/upload_chunk/0", json!({})),
        ("POST /models/nope/chunk/x", json!({})),
    ];
    assert_json_snapshot!(asked("ID", &requests).await);
}

#[tokio::test]
async fn nothing_is_streamed_while_streams_are_off() {
    let turn = async |on: Value| {
        let body = json!({"persistent": {"plugins.ml_commons.stream_enabled": on}});
        ok("PUT", "/_cluster/settings", Some(&body.to_string())).await;
    };
    let body = json!({"parameters": {"question": "x"}});
    let requests = [
        ("POST /models/nope/_predict/stream", body.clone()),
        ("POST /agents/nope/_execute/stream", body),
    ];
    turn(json!(false)).await;
    let mut all = asked("ID", &requests).await;
    turn(json!(true)).await;
    all.extend(asked("ID", &requests).await);
    turn(Value::Null).await;
    assert_json_snapshot!(all);
}
