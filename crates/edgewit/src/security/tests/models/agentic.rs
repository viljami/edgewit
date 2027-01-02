//! Searches that an agent writes (ADR 0506): it chooses an index only for who may search it.

use axum::{Json, Router, routing::post};
use rstest::rstest;
use serde_json::{Value, json};

use super::super::teams::Teams;

/// What a model says that chooses the index `index` first, and then writes the query.
fn said(index: &str, count: usize) -> Value {
    let arguments = json!({"question": "q", "index_name": index}).to_string();
    let call = json!({"id": "1", "type": "function", "function": {"name": "QueryPlanningTool", "arguments": arguments}});
    let (message, end) = if count > 2 {
        let query = json!({"dsl_query": {"query": {"match_all": {}}}}).to_string();
        (json!({"role": "assistant", "content": query}), "stop")
    } else {
        let message = json!({"role": "assistant", "content": "I look.", "tool_calls": [call]});
        (message, "tool_calls")
    };
    json!({"choices": [{"message": message, "finish_reason": end}]})
}

/// The address of such a model.
async fn model(index: &'static str) -> String {
    let answer = move |Json(asked): Json<Value>| async move {
        Json(said(
            index,
            asked["messages"].as_array().map_or(0, Vec::len),
        ))
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await;
    let listener = listener.expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let server = Router::new().route("/", post(answer));
    tokio::spawn(async move { axum::serve(listener, server).await });
    format!("http://127.0.0.1:{port}/")
}

/// Teams with the agent `a` of such a model, in the search pipeline `p`.
async fn asked(index: &'static str) -> Teams {
    let teams = Teams::start().await;
    teams
        .set(json!({
            "plugins.ml_commons.trusted_connector_endpoints_regex": ["http://127\\.0\\.0\\.1:.*"],
            "plugins.ml_commons.connector.private_ip_enabled": true,
        }))
        .await;
    let secret = Some(json!({"level": "secret"}));
    teams
        .ok("admin", "PUT /hidden/_doc/1?refresh=true", secret)
        .await;
    let body = "{\"messages\": [{\"role\": \"system\", \"content\": \"s\"}, {\"role\": \"user\", \"content\": \"u\"}${parameters._interactions:-}]${parameters.tool_configs:-}}";
    let connector = json!({
        "name": "c", "description": "d", "version": 1, "protocol": "http",
        "credential": {"key": "test-token"},
        "actions": [{"action_type": "predict", "method": "POST", "url": model(index).await, "request_body": body}],
    });
    let register = "POST /_plugins/_ml/models/_register?deploy=true";
    let given =
        json!({"name": "m", "function_name": "remote", "description": "d", "connector": connector});
    let made = teams.ok("admin", register, Some(given)).await;
    let agent = json!({
        "name": "a", "agent_id": "a", "type": "conversational",
        "llm": {"model_id": made["model_id"], "parameters": {"max_iteration": 3}},
        "memory": {"type": "conversation_index"},
        "parameters": {"_llm_interface": "openai/v1/chat/completions"},
        "tools": [{"type": "QueryPlanningTool"}],
    });
    teams
        .ok("admin", "POST /_plugins/_ml/agents/_register", Some(agent))
        .await;
    let steps = json!({"request_processors": [{"agentic_query_translator": {"agent_id": "a"}}]});
    teams
        .ok("admin", "PUT /_search/pipeline/p", Some(steps))
        .await;
    teams
}

#[rstest]
#[case::own("ann", "logs", 200, None)]
#[case::of_the_admin("admin", "hidden", 200, None)]
#[case::of_others(
    "ann",
    "hidden",
    403,
    Some("no permissions for [indices:data/read/search]")
)]
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_chooses_only_an_index_that_its_user_may_search(
    #[case] user: &str,
    #[case] index: &'static str,
    #[case] status: u16,
    #[case] refused: Option<&str>,
) {
    let teams = asked(index).await;
    let search = json!({"query": {"agentic": {"query_text": "what is there"}}});
    let request = "POST /logs/_search?search_pipeline=p";
    let (answered, answer) = teams.call(user, request, Some(search)).await;
    assert_eq!(answered, status, "{answer}");
    match refused {
        Some(why) => {
            let reason = answer["error"]["reason"].as_str().expect("a reason");
            assert!(reason.starts_with(why), "{answer}");
        }
        None => assert_eq!(answer["hits"]["hits"][0]["_index"], index, "{answer}"),
    }
}
