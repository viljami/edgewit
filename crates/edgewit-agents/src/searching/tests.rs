use rstest::rstest;
use serde_json::json;

use super::*;

fn agent(kind: &str, llm: &Value) -> Agent {
    let mut body = json!({
        "name": "a", "type": kind, "tools": [{"type": "QueryPlanningTool"}],
    });
    if kind != "flow" {
        body["llm"] = json!({"model_id": "m", "parameters": llm});
        body["app_type"] = json!("rag");
    }
    if kind != "flow" {
        body["memory"] = json!({"type": "conversation_index"});
    }
    Agent::read(&body, 0).expect("an agent")
}

fn part(name: &str, result: &Value) -> Value {
    let result = result
        .as_str()
        .map_or_else(|| result.to_string(), str::to_owned);
    json!({"name": name, "result": result})
}

fn call(name: &str) -> Value {
    let arguments = json!({"question": "q", "index_name": "pumps"}).to_string();
    json!({"choices": [{"message": {
        "content": "I plan.", "tool_calls": [{"function": {"name": name, "arguments": arguments}}],
    }}]})
}

fn claude(name: &str) -> Value {
    json!({"output": {"message": {"content": [
        {"text": "First."}, {"text": " "}, {"text": "Then."},
        {"toolUse": {"name": name, "input": {"index_name": "valves"}}},
    ]}}})
}

#[rstest]
#[case::one(&json!({"question": "q", "indices": ["pumps"]}), None)]
#[case::none(&json!({"question": "q"}), None)]
#[case::two(&json!({"indices": ["a", "b"]}), Some("Flow agent does not support multiple indices"))]
#[case::a_conversation(&json!({"memory_id": "m"}), Some("Flow agent does not support memory_id"))]
fn an_agent_that_only_runs_its_tools_takes_one_index(
    #[case] asked: &Value,
    #[case] refused: Option<&str>,
) {
    let flow = fits(&agent("flow", &json!({})), asked);
    assert_eq!(flow.err().map(|why| why.reason).as_deref(), refused);
    assert_eq!(fits(&agent("conversational", &json!({})), asked), Ok(()));
}

#[test]
fn an_agent_is_asked_for_an_index_and_told_how_to_answer() {
    let search = json!({"question": "q", "indices": ["pumps"], "query_fields": "[\"t\"]"});
    let told = asked(&agent("flow", &json!({})), &search).expect("parameters");
    let expected = json!({
        "question": "q", "index_name": "pumps", "query_fields": "[\"t\"]", "verbose": "true",
    });
    assert_eq!(json!(told), expected);

    let several = json!({"question": "q", "indices": ["a", "b"], "memory_id": "m"});
    let own = json!({"user_prompt": "mine"});
    let told = asked(&agent("conversational", &own), &several).expect("parameters");
    assert_eq!(told["index_name"], "[a, b]");
    assert_eq!(told["memory_id"], "m");
    assert_eq!(told["system_prompt"], include_str!("system.txt"));
    assert!(!told.contains_key("user_prompt"));

    let told = asked(
        &agent("conversational", &json!({})),
        &json!({"question": "q"}),
    );
    let told = told.expect("parameters");
    assert_eq!(told["user_prompt"], include_str!("user.txt"));
    assert!(!told.contains_key("index_name"));
}

#[test]
fn an_agent_of_another_kind_writes_no_queries() {
    let refused = asked(
        &agent("conversational_flow", &json!({})),
        &json!({"question": "q"}),
    );
    let why = refused.expect_err("a refusal").reason;
    assert_eq!(why, "Unsupported agent type: conversational_flow");
}

#[test]
fn a_flow_answers_with_its_query() {
    let flow = agent("flow", &json!({}));
    let parts = [part("r", &json!(" ")), part("r", &json!({"query": {}}))];
    let query = written(&flow, &parts).expect("a query");
    let expected = Written {
        query: r#"{"query":{}}"#.to_owned(),
        ..Written::default()
    };
    assert_eq!(query, expected);
    let why = written(&flow, &[]).expect_err("a refusal").reason;
    assert!(
        why.starts_with("Flow agent did not return valid DSL query."),
        "{why}"
    );
}

#[rstest]
#[case::openai(&call(PLANNER), Some("I plan."), Some("pumps"))]
#[case::another_tool(&call("find"), Some("I plan."), None)]
#[case::claude(&claude(PLANNER), Some("First.\nThen."), Some("valves"))]
#[case::another_tool_of_claude(&claude("find"), Some("First.\nThen."), None)]
#[case::no_call(&json!({"output": {"message": {"content": [{"text": "x"}]}}}), Some("done"), None)]
#[case::only_text(&json!({"choices": [{"message": {"content": "x"}}]}), Some("done"), None)]
#[case::no_answer(&json!("nothing"), Some("done"), None)]
fn a_conversation_says_what_it_did(
    #[case] turn: &Value,
    #[case] steps: Option<&str>,
    #[case] index: Option<&str>,
) {
    let last = json!({"dsl_query": {"query": {}}, "agent_steps_summary": "done"});
    let parts = [
        part("memory_id", &json!("m")),
        part("parent_interaction_id", &json!("p")),
        part("response", turn),
        part("response", &json!(format!("So: {last} ."))),
    ];
    let query = written(&agent("conversational", &json!({})), &parts).expect("a query");
    let expected = Written {
        query: r#"{"query":{}}"#.to_owned(),
        steps: steps.map(str::to_owned),
        memory: Some("m".to_owned()),
        index: index.map(str::to_owned),
    };
    assert_eq!(query, expected);
}

#[rstest]
#[case::nothing(&json!({"agent_steps_summary": "x"}))]
#[case::null(&json!({"dsl_query": null}))]
#[case::no_json(&json!("Sorry"))]
fn a_conversation_without_a_query_fails(#[case] answer: &Value) {
    let parts = [part("response", answer)];
    let refused = written(&agent("conversational", &json!({})), &parts);
    assert_eq!(refused.expect_err("a refusal").reason, NO_QUERY);
}
