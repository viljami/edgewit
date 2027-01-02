//! Searches that an agent writes (ADR 0506), with the answers of OpenSearch 3.10.1. The model of the tool answers with the
//! query that the question names.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::{
    agents::{make, pumps},
    setup::{App, reason},
};

/// `pumps` with the index `valves`, the agents `flow` and `talk`, and a search pipeline for each.
#[fixture]
async fn asked(#[future(awt)] pumps: App) -> App {
    let (status, answer) = pumps
        .call(
            "PUT /valves/_doc/1?refresh=true",
            Some(json!({"t": "a valve leaks"})),
        )
        .await;
    assert_eq!(status, 201, "{answer}");
    let body = "{\"messages\": [{\"role\": \"system\", \"content\": \"${parameters.system_prompt}\"}, \
                {\"role\": \"user\", \"content\": \"${parameters.user_prompt}\"}]}";
    let connector = json!({
        "name": "plan", "description": "Plans", "version": 1, "protocol": "http",
        "credential": {"key": "test-token"},
        "actions": [{
            "action_type": "predict", "method": "POST", "url": pumps.url.replace("/embeddings", "/agent"),
            "request_body": body,
        }],
    });
    pumps.model_of("plan", ("plan", connector)).await;
    let tool = json!({
        "type": "QueryPlanningTool",
        "parameters": {"model_id": "plan", "response_filter": "$.choices[0].message.content"},
    });
    make(&pumps, "flow", json!({"type": "flow", "tools": [tool]})).await;
    let talk = json!({
        "type": "conversational", "memory": {"type": "conversation_index"}, "tools": [tool],
        "llm": {"model_id": "chat", "parameters": {"max_iteration": 5}},
        "parameters": {"_llm_interface": "openai/v1/chat/completions"},
    });
    make(&pumps, "talk", talk).await;
    let rag = json!({
        "type": "conversational_flow", "app_type": "rag", "tools": [tool],
        "memory": {"type": "conversation_index"},
    });
    make(&pumps, "rag", rag).await;
    for agent in ["flow", "talk", "rag", "gone"] {
        let steps = json!({
            "request_processors": [{"agentic_query_translator": {"agent_id": agent}}],
            "response_processors": [
                {"agentic_context": {"agent_steps_summary": true, "dsl_query": true}},
            ],
        });
        pumps
            .done(&format!("PUT /_search/pipeline/{agent}"), steps)
            .await;
    }
    pumps
}

fn question(text: &str) -> Value {
    json!({"query": {"agentic": {"query_text": text}}})
}

/// The ids and indices of the hits of `answer`.
fn hits(answer: &Value) -> Vec<String> {
    let hits = answer["hits"]["hits"].as_array().into_iter().flatten();
    let mut hits: Vec<String> = hits
        .map(|hit| format!("{}/{}", hit["_index"], hit["_id"]).replace('"', ""))
        .collect();
    hits.sort_unstable();
    hits
}

const LEAKS: &str = r#"WRITE {"query":{"match":{"t":"leaks"}}}"#;

#[rstest]
#[tokio::test]
async fn an_agent_writes_the_query(#[future(awt)] asked: App) {
    let found = asked
        .done("POST /pumps/_search?search_pipeline=flow", question(LEAKS))
        .await;
    assert_eq!(hits(&found), ["pumps/1"]);
    assert_eq!(
        found["ext"],
        json!({"dsl_query": r#"{"query":{"match":{"t":"leaks"}}}"#})
    );

    let (_, told) = asked
        .heard
        .lock()
        .expect("a lock")
        .pop()
        .expect("a question");
    let told = told["messages"][1]["content"]
        .as_str()
        .expect("a prompt")
        .to_owned();
    for part in [
        "Index: pumps\n",
        r#"Mapping: "{\"_doc\":{\"properties\":{\"t\":"#,
        r#"Sample Document from index:"{\"t\":\"a \\\"pump\\\"\\nleaks\"}""#,
        "In UTC:\"Current date and time: ",
        "Query Fields: \n",
    ] {
        assert!(told.contains(part), "{part} in {told}");
    }

    let search = "POST /pumps/_search?search_pipeline=flow";
    let nothing = asked.done(search, question("no idea")).await;
    assert_eq!(hits(&nothing), ["pumps/1", "pumps/2"]);
    assert_eq!(
        nothing["ext"]["dsl_query"],
        r#"{"size":10,"query":{"match_all":{}}}"#
    );
    let plain = asked
        .done(search, json!({"query": {"match_all": {}}}))
        .await;
    assert_eq!(plain.get("ext"), None);
}

#[rstest]
#[tokio::test]
async fn an_agent_of_several_steps_chooses_the_index(#[future(awt)] asked: App) {
    let query = json!({"dsl_query": {"query": {"match": {"t": "leaks"}}}});
    let call = |index: &str| {
        let input = json!({"question": format!("WRITE {query}"), "index_name": index});
        question(&format!("CALL QueryPlanningTool {input}"))
    };
    let search = "POST /_search?search_pipeline=talk";
    let found = asked.done(search, call("valves")).await;
    assert_eq!(hits(&found), ["valves/1"]);
    let ext = &found["ext"];
    assert_eq!(ext["dsl_query"], r#"{"query":{"match":{"t":"leaks"}}}"#);
    let memory = ext["memory_id"]
        .as_str()
        .expect("a conversation")
        .to_owned();

    let mut again = call("pumps");
    again["query"]["agentic"]["memory_id"] = json!(memory);
    let found = asked
        .done("POST /_search?search_pipeline=talk", again)
        .await;
    assert_eq!(hits(&found), ["pumps/1"]);
    assert_eq!(found["ext"]["memory_id"], json!(memory));

    let mut line = call("valves");
    line["search_pipeline"] = json!("talk");
    let lines = format!("{{\"index\": \"pumps\"}}\n{line}\n");
    let many = asked
        .server
        .post("/_msearch")
        .content_type("application/x-ndjson");
    let many: Value = many.text(lines).await.json();
    assert_eq!(hits(&many["responses"][0]), ["valves/1"], "{many}");
}

const RUN: &str = "Agent execution error";
const INFO: &str = "Failed to get agent info";

#[rstest]
#[case::two_indices(
    "flow",
    "/pumps,valves",
    LEAKS,
    INFO,
    "Flow agent does not support multiple indices"
)]
#[case::no_index(
    "flow",
    "",
    LEAKS,
    RUN,
    "Validation error: missing or empty required parameters — index_name, question."
)]
#[case::missing(
    "flow",
    "/missing",
    LEAKS,
    RUN,
    "Index does not exist or is not available"
)]
#[case::not_a_query(
    "flow",
    "/pumps",
    r#"WRITE {"query":{"nope":{}}}"#,
    RUN,
    "unknown query [nope]"
)]
#[case::another_kind(
    "rag",
    "/pumps",
    LEAKS,
    RUN,
    "Unsupported agent type: conversational_flow"
)]
#[case::no_agent(
    "gone",
    "/pumps",
    LEAKS,
    INFO,
    "Failed to find agent with the provided agent id: gone"
)]
#[case::no_query(
    "talk",
    "/pumps",
    "x",
    RUN,
    "No valid 'dsl_query' found in conversational agent response. The agent must return a JSON object with 'dsl_query' field. Please check the agent configuration and prompts."
)]
#[tokio::test]
async fn a_search_fails_with_its_agent(
    #[future(awt)] asked: App,
    #[case] agent: &str,
    #[case] index: &str,
    #[case] text: &str,
    #[case] step: &str,
    #[case] why: &str,
) {
    let search = format!("POST {index}/_search?search_pipeline={agent}");
    let (status, answer) = asked.call(&search, Some(question(text))).await;
    assert_eq!(status, 400, "{answer}");
    let expected = format!("Agentic search failed - {step} - Agent ID: [{agent}], Error: [{why}]");
    assert_eq!(reason(&answer), expected);
    assert_eq!(answer["error"]["caused_by"]["reason"], why);
}
