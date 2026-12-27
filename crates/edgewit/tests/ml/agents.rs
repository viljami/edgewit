//! Agents (ADR 0351), with the answers of OpenSearch 3.10.1. The model calls the tool that it is told to, and says what that
//! brought.

use std::time::Duration;

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::setup::{App, app, reason};

const AGENTS: &str = "/_plugins/_ml/agents";
const MEMORY: &str = "/_plugins/_ml/memory";

/// Two pumps, and the model `chat`.
#[fixture]
pub async fn pumps(#[future(awt)] app: App) -> App {
    let body = "{\"model\": \"g\", \"messages\": [{\"role\": \"system\", \"content\": \"${parameters.system_prompt}\"}, \
                ${parameters._chat_history:-}{\"role\": \"user\", \"content\": \"${parameters.question}\"}\
                ${parameters._interactions:-}]${parameters.tool_configs:-}}";
    let connector = json!({
        "name": "chat", "description": "Answers", "version": 1, "protocol": "http",
        "credential": {"key": "test-token"},
        "actions": [
            {
                "action_type": "predict", "method": "POST", "url": app.url.replace("/embeddings", "/agent"),
                "headers": {"Authorization": "Bearer ${credential.key}"}, "request_body": body,
            },
            {
                "action_type": "execute", "method": "POST", "url": app.url.replace("/embeddings", "/echo"),
                "request_body": "{\"told\": \"${parameters.question}\"}",
            },
        ],
    });
    app.model_of("chat", ("chat", connector)).await;
    for (id, text) in [("1", "a \"pump\"\nleaks"), ("2", "the pump hums")] {
        let request = format!("PUT /pumps/_doc/{id}?refresh=true");
        let (status, answer) = app.call(&request, Some(json!({"t": text}))).await;
        assert_eq!(status, 201, "{answer}");
    }
    app
}

/// Makes an agent with the id `id`.
pub async fn make(app: &App, id: &str, mut agent: Value) {
    agent["agent_id"] = json!(id);
    agent["name"] = json!(id);
    let made = app.done(&format!("POST {AGENTS}/_register"), agent).await;
    assert_eq!(made, json!({"agent_id": id}));
}

/// Makes the agent `talker`, whose model chooses among tools, and which keeps what is said.
pub async fn talker(app: &App) {
    let agent = json!({
        "type": "conversational", "app_type": "chat", "memory": {"type": "conversation_index"},
        "llm": {"model_id": "chat", "parameters": {"max_iteration": 5}},
        "parameters": {"_llm_interface": "openai/v1/chat/completions"},
        "tools": [
            {"type": "SearchIndexTool", "name": "find", "include_output_in_agent_response": true},
            {"type": "WriteToScratchPadTool"},
            {"type": "ReadFromScratchPadTool"},
        ],
    });
    make(app, "talker", agent).await;
}

/// The status and the answer of the agent `id`.
async fn run(app: &App, id: &str, parameters: Value) -> (u16, Value) {
    let body = json!({"parameters": parameters});
    app.call(&format!("POST {AGENTS}/{id}/_execute"), Some(body))
        .await
}

/// The parts of the answer of the agent `id`, which has one.
async fn parts(app: &App, id: &str, parameters: Value) -> Vec<Value> {
    let (status, answer) = run(app, id, parameters).await;
    assert_eq!(status, 200, "{answer}");
    let parts = answer["inference_results"][0]["output"].as_array();
    parts.expect("parts").clone()
}

fn part(name: &str, result: &str) -> Value {
    json!({"name": name, "result": result})
}

#[rstest]
#[tokio::test]
async fn an_agent_is_made_changed_and_removed(#[future(awt)] app: App) {
    make(
        &app,
        "a",
        json!({"type": "flow", "tools": [{"type": "ListIndexTool"}]}),
    )
    .await;
    let one = format!("{AGENTS}/a");
    let mut shown = app.seen(&one).await;
    assert!(shown["created_time"].is_i64());
    shown["created_time"] = json!(1);
    shown["last_updated_time"] = json!(1);
    let tool = json!({"type": "ListIndexTool", "include_output_in_agent_response": false});
    let wanted = json!({
        "name": "a", "type": "flow", "tools": [tool], "is_hidden": false, "created_time": 1,
        "last_updated_time": 1,
    });
    assert_eq!(shown, wanted);
    let changed = app
        .done(&format!("PUT {one}"), json!({"description": "Lists"}))
        .await;
    assert_eq!(changed["result"], "updated");
    let search = json!({"query": {"match": {"description": "lists"}}});
    for method in ["GET", "POST"] {
        let found = app
            .done(&format!("{method} {AGENTS}/_search"), search.clone())
            .await;
        assert_eq!(found["hits"]["hits"][0]["_id"], "a");
    }
    let (status, gone) = app.call(&format!("DELETE {one}"), None).await;
    assert_eq!((status, &gone["result"]), (200, &json!("deleted")));
    let (status, answer) = app.call(&format!("GET {one}"), None).await;
    let why = "Failed to find agent with the provided agent id: a";
    assert_eq!((status, reason(&answer)), (404, why));
}

#[rstest]
#[tokio::test]
async fn an_agent_outlives_a_restart(#[future(awt)] mut app: App) {
    make(&app, "a", json!({"type": "flow"})).await;
    app.server = crate::serve(&app.data);
    assert_eq!(app.seen(&format!("{AGENTS}/a")).await["name"], "a");
}

#[rstest]
#[tokio::test]
async fn tools_are_listed(#[future(awt)] app: App) {
    let tools = app.seen("/_plugins/_ml/tools").await;
    assert_eq!(tools.as_array().map(Vec::len), Some(11));
    let one = app.seen("/_plugins/_ml/tools/AgentTool").await;
    assert_eq!(one["description"], "Use this tool to run any agent.");
    let (status, answer) = app.call("GET /_plugins/_ml/tools/nope", None).await;
    let why = "Failed to find tool information with the provided tool name: nope";
    assert_eq!((status, reason(&answer)), (404, why));
}

#[rstest]
#[tokio::test]
async fn tools_run_one_after_another(#[future(awt)] pumps: App) {
    let agent = json!({"type": "flow", "tools": [
        {"type": "SearchIndexTool", "name": "find", "include_output_in_agent_response": true,
         "parameters": {"output_filter": "$._source.t", "input":
            "{\"index\": \"pumps\", \"query\": {\"query\": {\"match\": {\"t\": \"${parameters.word}\"}}}}"}},
        {"type": "ConnectorTool", "parameters": {"connector_id": "chat", "question": "${parameters.find.output}"}},
    ]});
    make(&pumps, "flow", agent).await;
    let found = parts(&pumps, "flow", json!({"word": "hums"})).await;
    let told = json!({"name": "response", "dataAsMap": {"got": {"told": "the pump hums"}}});
    assert_eq!(found, [part("find.output", "the pump hums"), told]);
}

#[rstest]
#[tokio::test]
async fn a_model_uses_a_tool_and_answers(#[future(awt)] pumps: App) {
    talker(&pumps).await;
    let question = r#"CALL find {"index":"pumps","query":{"query":{"match":{"t":"leaks"}}}}"#;
    let found = parts(&pumps, "talker", json!({"question": question})).await;
    let hit = &found[2]["dataAsMap"]["additional_info"]["find.output"][0];
    let hit: Value = serde_json::from_str(hit.as_str().expect("a text")).expect("a hit");
    assert_eq!(hit["_source"], json!({"t": "a \"pump\"\nleaks"}));
    let answer = found[2]["dataAsMap"]["response"].as_str().expect("a text");
    assert!(answer.starts_with("SAID {\"_id\":\"1\""), "{answer}");
    // The model is told about the tools, and gets back what it said.
    let heard = pumps.heard.lock().expect("a lock").clone();
    let (first, second) = (&heard[0].1, &heard[1].1);
    assert_eq!(first["tools"][0]["function"]["name"], "find");
    assert_eq!(
        first["messages"][0]["content"],
        "You are a helpful assistant."
    );
    assert_eq!(second["messages"][2]["tool_calls"][0]["id"], "c1");
    assert_eq!(second["messages"][3]["tool_call_id"], "c1");
    // The conversation has the question, the answer and the three steps to it.
    let id = found[0]["result"].as_str().expect("an id");
    let kept = pumps.seen(&format!("{MEMORY}/{id}/messages")).await;
    assert_eq!(kept["messages"].as_array().map(Vec::len), Some(1));
    let kept = &kept["messages"][0];
    assert_eq!(
        (&kept["input"], &kept["response"]),
        (&json!(question), &json!(answer))
    );
    assert_eq!(kept["message_id"], found[1]["result"]);
    let message = kept["message_id"].as_str().expect("an id");
    let steps = pumps
        .seen(&format!("{MEMORY}/message/{message}/traces"))
        .await;
    let steps = steps["traces"].as_array().expect("steps").iter();
    let steps: Vec<&Value> = steps.map(|step| &step["origin"]).collect();
    assert_eq!(steps, ["LLM", "find", "LLM"]);
}

#[rstest]
#[tokio::test]
async fn a_model_knows_what_was_said_before(#[future(awt)] pumps: App) {
    talker(&pumps).await;
    let first = parts(&pumps, "talker", json!({"question": "one"})).await;
    let id = first[0]["result"].clone();
    for question in ["two", "three"] {
        let asked = json!({"question": question, "memory_id": id, "message_history_limit": 1, "disable_trace": true});
        parts(&pumps, "talker", asked).await;
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let heard = pumps
        .heard
        .lock()
        .expect("a lock")
        .last()
        .expect("a call")
        .1
        .clone();
    let texts: Vec<&Value> = heard["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|message| &message["content"])
        .skip(1)
        .collect();
    assert_eq!(texts, ["two", "SAID two", "three"]);
}

#[rstest]
#[tokio::test]
async fn an_answer_can_be_given_again(#[future(awt)] pumps: App) {
    talker(&pumps).await;
    let first = parts(&pumps, "talker", json!({"question": "one"})).await;
    let (id, message) = (&first[0]["result"], &first[1]["result"]);
    let again = json!({"memory_id": id, "regenerate_interaction_id": message});
    let second = parts(&pumps, "talker", again).await;
    assert_eq!(second[2]["dataAsMap"]["response"], "SAID one");
    let id = id.as_str().expect("an id");
    let kept = pumps.seen(&format!("{MEMORY}/{id}/messages")).await;
    assert_eq!(kept["messages"].as_array().map(Vec::len), Some(1));
    assert_eq!(kept["messages"][0]["message_id"], second[1]["result"]);
    let steps = pumps
        .seen(&format!(
            "{MEMORY}/message/{}/traces",
            second[1]["result"].as_str().expect("an id")
        ))
        .await;
    assert_eq!(steps["traces"].as_array().map(Vec::len), Some(1));
}

#[rstest]
#[tokio::test]
async fn a_message_of_another_conversation_is_not_there(#[future(awt)] pumps: App) {
    talker(&pumps).await;
    let first = parts(&pumps, "talker", json!({"question": "one"})).await;
    let second = parts(&pumps, "talker", json!({"question": "two"})).await;
    for name in ["parent_interaction_id", "regenerate_interaction_id"] {
        let mut asked = json!({"question": "x", "memory_id": first[0]["result"]});
        asked[name] = second[1]["result"].clone();
        let (status, answer) = run(&pumps, "talker", asked).await;
        assert_eq!(
            (status, &answer["error"]["type"]),
            (404, &json!("ResourceNotFoundException"))
        );
    }
}

#[rstest]
#[tokio::test]
async fn a_model_keeps_notes(#[future(awt)] pumps: App) {
    talker(&pumps).await;
    let question = r#"CALL WriteToScratchPadTool {"notes":"n1"}"#;
    let steps = parts(
        &pumps,
        "talker",
        json!({"question": question, "verbose": true}),
    )
    .await;
    assert_eq!(steps[3], part("response", "Wrote to scratchpad: n1"));
    assert_eq!(steps[4], part("response", "SAID Wrote to scratchpad: n1"));
}

#[rstest]
#[tokio::test]
async fn a_failure_is_told_to_the_model_or_kept(#[future(awt)] pumps: App) {
    talker(&pumps).await;
    let question = r#"CALL find {"index":"nope","query":{}}"#;
    let steps = parts(
        &pumps,
        "talker",
        json!({"question": question, "verbose": true}),
    )
    .await;
    let why = "Failed to run the tool find with the error message no such index [nope].";
    assert_eq!(steps[3], part("response", why));
    let agent = json!({"type": "conversational", "llm": {"model_id": "nope"}, "memory": {"type": "conversation_index"}});
    make(&pumps, "lost", agent).await;
    let made = pumps.done(&format!("POST {MEMORY}"), json!({})).await;
    let asked = json!({"question": "x", "memory_id": made["memory_id"]});
    let (status, answer) = run(&pumps, "lost", asked).await;
    let wanted = json!({"status": 404, "error": {
        "type": "OpenSearchStatusException", "reason": "System Error", "details": "Failed to find model",
    }});
    assert_eq!((status, answer), (404, wanted));
    let id = made["memory_id"].as_str().expect("an id");
    let kept = pumps.seen(&format!("{MEMORY}/{id}/messages")).await;
    assert_eq!(
        kept["messages"][0]["response"],
        "Agent execution failed: Failed to find model"
    );
}

#[rstest]
#[tokio::test]
async fn an_agent_is_a_tool_of_another_one(#[future(awt)] pumps: App) {
    make(
        &pumps,
        "inner",
        json!({"type": "flow", "tools": [{"type": "MLModelTool", "parameters": {
            "model_id": "chat", "response_field": "usage", "system_prompt": "Be brief.",
        }}]}),
    )
    .await;
    let tool = |id: &str| json!({"type": "flow", "tools": [{"type": "AgentTool", "parameters": {"agent_id": id}}]});
    make(&pumps, "outer", tool("inner")).await;
    let found = parts(&pumps, "outer", json!({"question": "x"})).await;
    let count = r#"{"completion_tokens":2,"prompt_tokens":10,"total_tokens":12}"#;
    assert_eq!(found, [part("response", count)]);
    make(&pumps, "endless", tool("endless")).await;
    let (status, answer) = run(&pumps, "endless", json!({})).await;
    let why = "agents run each other more than 8 deep";
    assert_eq!((status, &answer["error"]["details"]), (400, &json!(why)));
}

#[rstest]
#[tokio::test]
async fn a_conversation_goes_through_tools(#[future(awt)] pumps: App) {
    let agent = json!({"type": "conversational_flow", "app_type": "rag", "memory": {"type": "conversation_index"}, "tools": [
        {"type": "IndexMappingTool", "name": "map"},
        {"type": "ConnectorTool", "name": "ask", "parameters": {"connector_id": "chat"}},
    ]});
    make(&pumps, "steps", agent).await;
    let first = parts(
        &pumps,
        "steps",
        json!({"question": "one", "index": "pumps"}),
    )
    .await;
    let names: Vec<&Value> = first.iter().map(|part| &part["name"]).collect();
    assert_eq!(names, ["memory_id", "parent_message_id", "response"]);
    assert_eq!(first[2]["dataAsMap"]["got"], json!({"told": "one"}));
    let message = first[1]["result"].as_str().expect("an id");
    let steps = pumps
        .seen(&format!("{MEMORY}/message/{message}/traces"))
        .await;
    let step = &steps["traces"][0];
    assert_eq!(
        (&step["origin"], &step["input"]),
        (&json!("map"), &json!("one"))
    );
    assert!(
        step["response"]
            .as_str()
            .expect("a text")
            .starts_with("index: pumps\n")
    );
}

/// Waits for the task `id` to end.
async fn ended(app: &App, id: &Value) -> Value {
    let path = format!("/_plugins/_ml/tasks/{}", id.as_str().expect("an id"));
    for _ in 0..200 {
        let task = app.seen(&path).await;
        if task["state"] != "RUNNING" && task["state"] != "CREATED" {
            return task;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the task goes on");
}

#[rstest]
#[tokio::test]
async fn an_agent_can_run_while_nobody_waits(#[future(awt)] pumps: App) {
    talker(&pumps).await;
    let begin = |id: &str| format!("POST {AGENTS}/{id}/_execute?async=true");
    let begun = pumps
        .done(&begin("talker"), json!({"parameters": {"question": "one"}}))
        .await;
    assert_eq!(begun["status"], "RUNNING");
    let task = ended(&pumps, &begun["task_id"]).await;
    assert_eq!(
        (&task["task_type"], &task["function_name"]),
        (&json!("AGENT_EXECUTION"), &json!("AGENT"))
    );
    assert_eq!(
        (&task["state"], &task["is_async"]),
        (&json!("COMPLETED"), &json!(true))
    );
    let answer = &task["response"];
    assert_eq!(answer["memory_id"], begun["response"]["memory_id"]);
    assert_eq!(
        answer["parent_interaction_id"],
        begun["response"]["parent_interaction_id"]
    );
    assert_eq!(
        answer["inference_results"][0]["output"][2]["dataAsMap"]["response"],
        "SAID one"
    );
    make(&pumps, "bare", json!({"type": "flow"})).await;
    let begun = pumps.done(&begin("bare"), json!({"parameters": {}})).await;
    assert_eq!(begun.get("response"), None);
    let task = ended(&pumps, &begun["task_id"]).await;
    let why = json!({"error_message": "no tool configured"});
    assert_eq!(
        (&task["state"], &task["response"]),
        (&json!("FAILED"), &why)
    );
}

#[rstest]
#[case::nothing(json!({}), 400, "Agent input data can not be empty.")]
#[case::messages(json!({"input": "hi"}), 400, "[input] is not supported by Edgewit")]
#[case::both(json!({"parameters": {"parent_interaction_id": "a", "regenerate_interaction_id": "b"}}), 400, "Provide either `parent_interaction_id` to update an existing interaction, or `regenerate_interaction_id` to create a new one.")]
#[case::no_conversation(json!({"parameters": {"regenerate_interaction_id": "b"}}), 400, "A memory ID must be provided to regenerate.")]
#[case::another_conversation(json!({"parameters": {"question": "q", "memory_id": "nope"}}), 404, "Memory [nope] not found")]
#[case::no_question(json!({"parameters": {}}), 400, "[question] is missing")]
#[case::too_much(json!({"parameters": {"question": "q", "message_history_limit": 10001}}), 400, "[message_history_limit] must be a number up to 10000")]
#[tokio::test]
async fn an_agent_does_not_answer(
    #[future(awt)] pumps: App,
    #[case] body: Value,
    #[case] status: u16,
    #[case] why: &str,
) {
    talker(&pumps).await;
    let (got, answer) = pumps
        .call(&format!("POST {AGENTS}/talker/_execute"), Some(body))
        .await;
    assert_eq!((got, &answer["error"]["details"]), (status, &json!(why)));
}

#[rstest]
#[tokio::test]
async fn a_tool_runs_without_an_agent(#[future(awt)] pumps: App) {
    let run = "POST /_plugins/_ml/tools/_execute";
    let asked = json!({"parameters": {"index": "pumps", "query": {"size": 1}, "return_raw_response": true}});
    let found = pumps.done(&format!("{run}/SearchIndexTool"), asked).await;
    let found = &found["inference_results"][0]["output"][0]["dataAsMap"];
    assert_eq!(found["hits"]["total"]["value"], 2);
    let (status, answer) = pumps
        .call(&format!("{run}/Nope"), Some(json!({"parameters": {}})))
        .await;
    assert_eq!(
        (status, &answer["error"]["details"]),
        (400, &json!("Tool not found: Nope"))
    );
}

#[rstest]
#[tokio::test]
async fn the_models_are_searched_like_an_index(#[future(awt)] pumps: App) {
    let asked = json!({"parameters": {"index": ".plugins-ml-model", "query": {"query": {"match_all": {}}}}});
    let found = pumps
        .done("POST /_plugins/_ml/tools/_execute/SearchIndexTool", asked)
        .await;
    let found = found["inference_results"][0]["output"][0]["result"]
        .as_str()
        .expect("a text");
    assert!(found.contains("\"_id\":\"chat\""), "{found}");
}

#[rstest]
#[tokio::test]
async fn a_cluster_can_go_without_agents(#[future(awt)] pumps: App) {
    make(&pumps, "a", json!({"type": "flow"})).await;
    let off = json!({"persistent": {"plugins.ml_commons.agent_framework_enabled": false}});
    pumps.done("PUT /_cluster/settings", off).await;
    let why = "Agent Framework is currently disabled. To enable it, update the setting \
               \"plugins.ml_commons.agent_framework_enabled\" to true.";
    for request in [
        "GET /_plugins/_ml/agents/a",
        "PUT /_plugins/_ml/agents/a",
        "DELETE /_plugins/_ml/agents/a",
        "POST /_plugins/_ml/agents/_register",
        "POST /_plugins/_ml/agents/_search",
        "POST /_plugins/_ml/agents/a/_execute",
        "POST /_plugins/_ml/tools/_execute/ListIndexTool",
    ] {
        let (status, answer) = pumps.call(request, Some(json!({}))).await;
        assert_eq!((status, reason(&answer)), (500, why), "{request}");
    }
    pumps.seen("/_plugins/_ml/tools").await;
}
