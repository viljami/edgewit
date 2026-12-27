//! `_plugins/_ml/agents` of the type `plan_execute_and_reflect`, as far as they need no model.
//! <https://docs.opensearch.org/3.10/ml-commons-plugin/agents-tools/agents/plan-execute-reflect/>

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::call::{call, ok};

const API: &str = "/_plugins/_ml/agents";

/// Makes an agent that plans, with these `parameters`: its id.
async fn made(parameters: Value) -> String {
    let agent = json!({
        "name": "p", "type": "plan_execute_and_reflect", "description": "d", "app_type": "a",
        "llm": {"model_id": "m"}, "memory": {"type": "conversation_index"}, "parameters": parameters,
        "tools": [{"type": "ListIndexTool"}],
    });
    let agent = agent.to_string();
    let made = ok("POST", &format!("{API}/_register"), Some(&agent)).await;
    made["agent_id"].as_str().expect("an id").to_owned()
}

async fn kept(id: &str) -> Value {
    let mut agent = ok("GET", &format!("{API}/{id}"), None).await;
    for time in ["created_time", "last_updated_time"] {
        agent[time] = json!("[time]");
    }
    agent
}

/// The status and the answer of the agent `id`.
async fn run(id: &str, parameters: Value) -> (u16, Value) {
    let body = json!({"parameters": parameters}).to_string();
    let (status, answer) = call("POST", &format!("{API}/{id}/_execute"), Some(&body)).await;
    (status.as_u16(), answer)
}

#[tokio::test]
async fn an_agent_that_plans_has_one_that_does_the_steps() {
    let mut agent = kept(&made(json!({"a": 1})).await).await;
    let does = agent["parameters"]["executor_agent_id"].take();
    assert_json_snapshot!("an_agent_that_plans", agent);
    let does = kept(does.as_str().expect("an id")).await;
    assert_json_snapshot!("an_agent_that_does_the_steps", does);
    let agent = kept(&made(json!({"executor_agent_id": "x"})).await).await;
    assert_eq!(agent["parameters"], json!({"executor_agent_id": "x"}));
}

#[tokio::test]
async fn an_agent_without_steps_says_so() {
    let id = made(json!({"_llm_interface": "openai/v1/chat/completions"})).await;
    let asked = json!({"question": "q", "max_steps": 0, "include_token_usage": true});
    let (status, answer) = run(&id, asked).await;
    assert_eq!(status, 200, "{answer}");
    let parts = answer["inference_results"][0]["output"].as_array();
    let [memory, message, said] = parts.expect("parts").as_slice() else {
        panic!("three parts: {answer}")
    };
    assert_eq!(
        (&memory["name"], &message["name"]),
        (&json!("memory_id"), &json!("parent_interaction_id"))
    );
    let text = "Max Steps Limit (0) Reached. Use memory_id with same task to restart.";
    assert_eq!(
        *said,
        json!({"name": "response", "dataAsMap": {"response": text}})
    );
    let message = message["result"].as_str().expect("an id");
    let path = format!("/_plugins/_ml/memory/message/{message}");
    let kept = ok("GET", &path, None).await;
    assert_eq!(
        (&kept["input"], &kept["response"]),
        (&json!("q"), &json!(text))
    );
    assert!(kept.get("additional_info").is_none());
}

#[rstest]
#[case::another_interface(json!({"_llm_interface": "gemini/v1beta/generatecontent"}), "Unsupported llm interface: gemini/v1beta/generatecontent")]
#[tokio::test]
async fn an_agent_cannot_plan(#[case] parameters: Value, #[case] why: &str) {
    let id = made(parameters).await;
    let (status, answer) = run(&id, json!({"question": "q"})).await;
    let error = json!({"type": "MLException", "reason": "System Error", "details": why});
    assert_eq!((status, &answer["error"]), (500, &error));
}

#[tokio::test]
async fn an_agent_needs_a_model_to_plan() {
    let agent = r#"{"name": "p", "type": "plan_execute_and_reflect"}"#;
    let (status, answer) = call("POST", &format!("{API}/_register"), Some(agent)).await;
    let why = "We need model information for the conversational agent type";
    assert_eq!(
        (status.as_u16(), &answer["error"]["reason"]),
        (400, &json!(why))
    );
}
