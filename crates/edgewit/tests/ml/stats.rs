//! What a node counts of its models (ADR 0371): calls, failures and how long they took.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    MODELS,
    local::node,
    setup::{App, app},
};

const STATS: &str = "/_plugins/_ml/stats";
const PROFILE: &str = "/_plugins/_ml/profile";

/// What the only node says at `path`.
async fn said(app: &App, path: &str) -> Value {
    let answer = app.seen(path).await;
    let nodes = answer["nodes"].as_object().map(|nodes| nodes.values());
    let node = nodes.and_then(|mut nodes| nodes.next());
    node.cloned().unwrap_or_default()
}

/// Calls the model `m`, which its server refuses when `body` lacks the texts: the status.
async fn predict(app: &App, body: Value) -> u16 {
    let request = format!("POST {MODELS}/m/_predict");
    app.call(&request, Some(body)).await.0
}

fn count(all: u64) -> Value {
    json!({"ml_action_request_count": all})
}

#[rstest]
#[tokio::test]
async fn calls_are_counted_and_timed(#[future(awt)] app: App) {
    app.model().await;
    // The model was never deployed: its first call does that.
    assert_eq!(app.seen(PROFILE).await, json!({}));
    for _ in 0..2 {
        assert_eq!(
            predict(&app, json!({"parameters": {"input": ["a"]}})).await,
            200
        );
    }
    assert_eq!(predict(&app, json!({"parameters": {}})).await, 400);
    let nobody = format!("POST {MODELS}/nope/_predict");
    assert_eq!(app.call(&nobody, Some(json!({}))).await.0, 404);

    let calls = json!({"ml_action_request_count": 3, "ml_action_failure_count": 1});
    assert_eq!(
        said(&app, STATS).await,
        json!({
            "ml_executing_task_count": 0, "ml_request_count": 4, "ml_failure_count": 1, "ml_deployed_model_count": 1,
            "ml_circuit_breaker_trigger_count": 0,
            "algorithms": {"remote": {"register": count(1), "predict": calls}},
            "models": {"m": {"predict": calls}},
        })
    );
    let shown = said(&app, &format!("{PROFILE}/models/m")).await;
    let model = &shown["models"]["m"];
    let (calls, requests) = (
        &model["model_inference_stats"],
        &model["predict_request_stats"],
    );
    assert_eq!(
        (&calls["count"], &requests["count"]),
        (&json!(2), &json!(3))
    );
    assert!(requests["max"].as_f64() >= calls["max"].as_f64(), "{shown}");
    assert!(calls["min"].as_f64() > Some(0.0), "{shown}");
}

#[rstest]
#[tokio::test]
async fn a_model_is_counted_until_it_is_gone(#[future(awt)] app: App) {
    let connector = json!({"name": "m", "model_id": "m", "function_name": "remote", "connector": app.connector()});
    app.done(&format!("POST {MODELS}/_upload?deploy=true"), connector)
        .await;
    assert_eq!(
        predict(&app, json!({"parameters": {"input": ["a"]}})).await,
        200
    );
    let request = format!("POST {MODELS}/_unload");
    for _ in 0..2 {
        // The second time there is nothing left to do, and nothing to count.
        app.done(&request, json!({"model_ids": ["m"]})).await;
    }
    let of_model = json!({"deploy": count(1), "predict": count(1), "undeploy": count(1)});
    let path = format!("{STATS}/ml_deployed_model_count");
    assert_eq!(
        said(&app, &path).await,
        json!({"ml_deployed_model_count": 0, "algorithms": {}, "models": {"m": of_model}})
    );
    // How long the calls took is about the time before.
    assert_eq!(app.seen(PROFILE).await, json!({}));
    app.done(&format!("POST {MODELS}/m/_load"), json!({})).await;
    let shown = said(&app, PROFILE).await;
    assert_eq!(shown["models"]["m"]["model_state"], "DEPLOYED");
    assert_eq!(shown["models"]["m"].get("predict_request_stats"), None);
    app.done(&format!("POST {MODELS}/m/_unload"), json!({}))
        .await;
    app.call(&format!("DELETE {MODELS}/m"), None).await;
    assert_eq!(said(&app, STATS).await["models"], json!({}));
}

#[rstest]
#[tokio::test]
async fn agents_and_tools_are_counted(#[future(awt)] app: App) {
    let agent =
        json!({"name": "a", "agent_id": "a", "type": "flow", "tools": [{"type": "ListIndexTool"}]});
    app.done("POST /_plugins/_ml/agents/_register", agent).await;
    let question = json!({"parameters": {"question": "?"}});
    let request = "POST /_plugins/_ml/agents/a/_execute";
    app.done(request, question.clone()).await;
    let later = format!("{request}?async=true");
    let task = app.done(&later, question.clone());
    let task = task.await["task_id"].as_str().expect("an id").to_owned();
    let path = format!("/_plugins/_ml/tasks/{task}");
    while app.seen(&path).await["state"] != "COMPLETED" {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    app.done("POST /_plugins/_ml/tools/_execute/ListIndexTool", question)
        .await;
    let shown = said(&app, STATS).await;
    assert_eq!(
        shown["algorithms"],
        json!({"agent": {"execute": count(2)}, "tool": {"execute": count(1)}})
    );
}

/// A model that runs inside Edgewit is there when it is in memory, and says how much of it that takes.
#[rstest]
#[tokio::test]
async fn a_model_inside_says_how_big_it_is(#[future(awt)] node: App) {
    node.registered("bert-onnx", &json!({})).await;
    assert_eq!(node.seen(PROFILE).await, json!({}));
    assert_eq!(node.deployed("bert-onnx").await["state"], "COMPLETED");
    let shown = said(&node, PROFILE).await;
    let bytes = shown["models"]["bert-onnx"]["memory_size_estimation_cpu"].as_u64();
    assert!(bytes > Some(1000), "{shown}");
    let shown = said(&node, STATS).await;
    assert_eq!(shown["ml_deployed_model_count"], 1);
    assert_eq!(
        shown["algorithms"],
        json!({"text_embedding": {"register": count(1), "deploy": count(1)}})
    );
    // Its archive is not there, so the task fails.
    let missing = json!({"url": format!("{}/files/missing.zip", node.url)});
    assert_eq!(
        node.registered("missing", &missing).await["state"],
        "FAILED"
    );
    let failed = json!({"ml_action_request_count": 2, "ml_action_failure_count": 1});
    let shown = said(&node, STATS).await;
    assert_eq!(shown["algorithms"]["text_embedding"]["register"], failed);
}
