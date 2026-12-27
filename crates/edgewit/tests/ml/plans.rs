//! Agents that plan (ADR 0351): one model plans the steps, and another agent does them.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::setup::{App, app};

const AGENTS: &str = "/_plugins/_ml/agents";

/// The agent `planner`.
#[fixture]
async fn planner(#[future(awt)] app: App) -> App {
    let body = "{\"messages\": [{\"role\": \"system\", \"content\": \"${parameters.system_prompt}\"}, \
                ${parameters._chat_history:-}{\"role\": \"user\", \"content\": \"${parameters.prompt}\"}\
                ${parameters._interactions:-}]${parameters.tool_configs:-}}";
    let connector = json!({
        "name": "chat", "version": 1, "protocol": "http", "credential": {"key": "test-token"},
        "actions": [{
            "action_type": "predict", "method": "POST", "url": app.url.replace("/embeddings", "/agent"),
            "headers": {"Authorization": "Bearer ${credential.key}"}, "request_body": body,
        }],
    });
    app.model_of("chat", ("chat", connector)).await;
    let agent = json!({
        "name": "planner", "agent_id": "planner", "type": "plan_execute_and_reflect",
        "memory": {"type": "conversation_index"}, "llm": {"model_id": "chat"},
        "parameters": {"_llm_interface": "openai/v1/chat/completions"},
        "tools": [{"type": "ListIndexTool", "name": "list", "include_output_in_agent_response": true}],
    });
    app.done(&format!("POST {AGENTS}/_register"), agent).await;
    app
}

/// What the agent answers to `parameters`: its parts.
async fn run(app: &App, parameters: Value) -> Value {
    let body = json!({"parameters": parameters});
    let run = format!("POST {AGENTS}/planner/_execute");
    app.done(&run, body).await["inference_results"][0]["output"].take()
}

fn part<'a>(parts: &'a Value, name: &str) -> &'a Value {
    let mut parts = parts.as_array().expect("parts").iter();
    parts.find(|part| part["name"] == name).expect("the part")
}

fn id<'a>(parts: &'a Value, name: &str) -> &'a str {
    part(parts, name)["result"].as_str().expect("an id")
}

fn of<'a>(parts: &'a Value, name: &str) -> &'a Value {
    &part(parts, name)["dataAsMap"]
}

#[rstest]
#[tokio::test]
async fn an_agent_plans_and_another_does_the_steps(#[future(awt)] planner: App) {
    let kept = planner.seen(&format!("{AGENTS}/planner")).await;
    let does = kept["parameters"]["executor_agent_id"].as_str();
    let does = planner
        .seen(&format!("{AGENTS}/{}", does.expect("an id")))
        .await;
    assert_eq!(
        (&does["name"], &does["type"]),
        (&json!("planner (ReAct)"), &json!("CONVERSATIONAL"))
    );
    let asked = json!({"question": "CALL list {}", "include_token_usage": true});
    let parts = run(&planner, asked).await;
    let answer = of(&parts, "response")["response"].as_str();
    let answer = answer.expect("a text");
    assert!(answer.starts_with("SAID "), "{answer}");
    let usage = &of(&parts, "token_usage")["per_model_usage"][0];
    // Two plans, and two turns for the step.
    assert_eq!(
        (&usage["call_count"], &usage["total_tokens"]),
        (&json!(4), &json!(48))
    );
    let message = id(&parts, "parent_interaction_id");
    let memory = "/_plugins/_ml/memory/message";
    let message = planner.seen(&format!("{memory}/{message}")).await;
    assert_eq!(
        (&message["input"], &message["response"]),
        (&json!("CALL list {}"), &json!(answer))
    );
    let traces = format!(
        "{memory}/{}/traces",
        message["message_id"].as_str().expect("an id")
    );
    let traces = planner.seen(&traces).await["traces"].take();
    assert_eq!(traces.as_array().map(Vec::len), Some(1));
    assert_eq!(
        (&traces[0]["input"], &traces[0]["origin"]),
        (&json!("CALL list {}"), &json!("PlanExecuteReflect Agent"))
    );
    let step = id(&parts, "executor_agent_parent_interaction_id");
    let step = planner.seen(&format!("{memory}/{step}")).await;
    assert_eq!(step["memory_id"], id(&parts, "executor_agent_memory_id"));
}

#[rstest]
#[tokio::test]
async fn a_plan_goes_on_from_a_conversation(#[future(awt)] planner: App) {
    let first = run(&planner, json!({"question": "Hello"})).await;
    let asked = json!({"question": "Again", "memory_id": id(&first, "memory_id")});
    run(&planner, asked).await;
    let heard = planner.heard.lock().expect("a lock");
    let asked = heard.iter().rev().nth(2).expect("the first plan");
    let prompt = asked.1["messages"][1]["content"]
        .as_str()
        .expect("a prompt");
    assert!(prompt.contains("[Hello, SAID Hello]"), "{prompt}");
}

#[rstest]
#[tokio::test]
async fn a_plan_ends_after_the_most_steps(#[future(awt)] planner: App) {
    let parts = run(&planner, json!({"question": "Hello", "max_steps": 0})).await;
    let answer = of(&parts, "response")["response"].as_str();
    let wanted = "Max Steps Limit (0) Reached. Use memory_id with same task to restart.";
    assert_eq!(answer, Some(wanted));
}

#[rstest]
#[tokio::test]
async fn the_agent_that_does_the_steps_is_missing(#[future(awt)] planner: App) {
    let change = json!({"parameters": {
        "_llm_interface": "openai/v1/chat/completions", "executor_agent_id": "nope",
    }});
    planner.done(&format!("PUT {AGENTS}/planner"), change).await;
    let body = json!({"parameters": {"question": "Hello"}});
    let run = format!("POST {AGENTS}/planner/_execute");
    let (status, answer) = planner.call(&run, Some(body)).await;
    let why = "Failed to find agent with the provided agent id: nope";
    assert_eq!((status, &answer["error"]["details"]), (404, &json!(why)));
}
