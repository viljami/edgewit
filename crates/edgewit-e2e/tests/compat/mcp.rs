//! `_plugins/_ml/mcp`: the server of the Model Context Protocol, whose tools other programs use.
//! <https://docs.opensearch.org/3.10/ml-commons-plugin/api/mcp-server-apis/index/>

use std::time::Duration;

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::unique_name,
};

const API: &str = "/_plugins/_ml/mcp";
const STARTING: &str = "Failed to search mcp tools index with error: all shards failed";

/// Has the server on: other tests need it too, so nobody turns it off.
async fn on() {
    let on = json!({"persistent": {"plugins.ml_commons.mcp_server_enabled": true}});
    ok("PUT", "/_cluster/settings", Some(&on.to_string())).await;
}

/// The status and the answer of a change of the tools.
async fn change(what: &str, body: &Value) -> (u16, Value) {
    let path = format!("{API}/tools/_{what}");
    let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
    (status.as_u16(), answer)
}

/// Serves `tool` with a name of its own, which this gives.
async fn served(mut tool: Value) -> String {
    on().await;
    let name = unique_name("tool");
    tool["name"] = json!(name);
    let tools = json!({"tools": [tool]});
    let (mut status, mut answer) = change("register", &tools).await;
    for _ in 0..100 {
        // The first tool makes the index in OpenSearch, which another test may ask before it has started.
        if answer["error"]["reason"] != STARTING {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        (status, answer) = change("register", &tools).await;
    }
    assert_eq!(status, 200, "{answer}");
    let nodes = answer.as_object().expect("nodes");
    assert!(!nodes.is_empty());
    assert!(nodes.values().all(|node| *node == json!({"created": true})));
    name
}

async fn sent(body: &Value) -> Value {
    ok("POST", API, Some(&body.to_string())).await
}

/// The tool `name` in the list that `tools` is.
fn find(tools: &Value, name: &str) -> Option<Value> {
    let tools = tools.as_array().expect("a list");
    let found = tools.iter().find(|tool| tool["name"] == name)?;
    let mut found = found.clone();
    found["name"] = json!("[name]");
    for time in ["create_time", "last_update_time"] {
        if found.get(time).is_some() {
            found[time] = json!("[time]");
        }
    }
    Some(found)
}

async fn kept(name: &str) -> Option<Value> {
    let tools = ok("GET", &format!("{API}/tools/_list"), None).await;
    find(&tools["tools"], name)
}

#[tokio::test]
async fn a_tool_is_served() {
    let name = served(json!({
        "type": "SearchIndexTool", "description": "finds", "parameters": {"index": ["a"], "n": 1}, "x": 1,
        "attributes": {"input_schema": {"type": "object", "properties": {"input": {"type": "object"}}}},
    }))
    .await;
    assert_json_snapshot!("a_served_tool", kept(&name).await);
    let list = json!({"jsonrpc": "2.0", "id": "a", "method": "tools/list"});
    let listed = sent(&list).await;
    assert_eq!(listed["id"], "a");
    assert_json_snapshot!(
        "a_tool_of_a_program",
        find(&listed["result"]["tools"], &name)
    );
    let change_of =
        json!({"name": name, "type": "ListIndexTool", "parameters": {"index": "b", "k": true}});
    let (status, answer) = change("update", &json!({"tools": [change_of]})).await;
    assert_eq!(status, 200, "{answer}");
    assert_json_snapshot!("a_changed_tool", kept(&name).await);
    let (status, answer) = change("remove", &json!([name])).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(kept(&name).await, None);
}

#[rstest]
#[case::no_tools("register", json!({}), 400, "Validation Failed: 1: tools list can not be null;")]
#[case::no_type("register", json!({"tools": [{"name": "x"}]}), 400, "type field required")]
#[case::no_name("register", json!({"tools": [{"type": "ListIndexTool"}]}), 400, "Validation Failed: 1: tool name can not be null or blank;")]
#[case::another_type("register", json!({"tools": [{"type": "Nope", "name": "x"}]}), 400, "Validation Failed: 1: Unrecognized tool in request;")]
#[case::twice("register", json!({"tools": [{"type": "ListIndexTool", "name": "x"}, {"type": "ListIndexTool", "name": "x"}]}), 400, "Validation Failed: 1: duplicate tool name: x found in the request;")]
#[case::a_taken_name("register", json!({"tools": [{"type": "ListIndexTool", "name": "NAME"}]}), 400, "Unable to register tool: a tool with the same name already exists.")]
#[case::no_change("update", json!({"tools": []}), 400, "Validation Failed: 1: tools list can not be null;")]
#[case::a_change_without_a_name("update", json!({"tools": [{"description": "x"}]}), 400, "name field required")]
#[case::a_change_of_none("update", json!({"tools": [{"name": "nope"}]}), 500, "Failed to update tools as none of them is found in index")]
#[case::a_change_of_one("update", json!({"tools": [{"name": "nope"}, {"name": "NAME"}]}), 500, "Failed to find one or more requested tools in system index")]
#[case::no_names("remove", json!([]), 400, "Validation Failed: 1: tools list can not be null;")]
#[case::other_names("remove", json!(["nope"]), 500, "Unable to remove tools as no tool in the request found in system index")]
#[case::another_name("remove", json!(["nope", "NAME"]), 500, "Unable to remove tools as these tools: [nope] are not found in system index")]
#[tokio::test]
async fn a_change_is_refused(
    #[case] what: &str,
    #[case] body: Value,
    #[case] status: u16,
    #[case] why: &str,
) {
    let name = served(json!({"type": "ListIndexTool"})).await;
    let body = body.to_string().replace("NAME", &name);
    let body: Value = serde_json::from_str(&body).expect("a body");
    let answer = change(what, &body).await;
    assert_eq!(
        (answer.0, &answer.1["error"]["reason"]),
        (status, &json!(why))
    );
}

#[rstest]
#[case::ping("ping", json!({}))]
#[case::prompts("prompts/list", json!({"prompts": []}))]
#[case::resources("resources/list", json!({"resources": []}))]
#[tokio::test]
async fn a_message_is_answered(#[case] method: &str, #[case] result: Value) {
    on().await;
    let answer = sent(&json!({"jsonrpc": "2.0", "id": 2, "method": method})).await;
    assert_eq!(answer, json!({"jsonrpc": "2.0", "id": 2, "result": result}));
}

#[rstest]
#[case::known("2025-06-18", "2025-06-18")]
#[case::unknown("2020-01-01", "2025-11-25")]
#[tokio::test]
async fn a_program_is_welcome(#[case] wanted: &str, #[case] offered: &str) {
    on().await;
    let who = json!({"name": "c", "version": "1"});
    let params = json!({"protocolVersion": wanted, "capabilities": {}, "clientInfo": who});
    let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params});
    let answer = sent(&hello).await;
    assert_eq!(answer["result"]["protocolVersion"], offered);
    let told = json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string();
    let (status, _) = call("POST", API, Some(&told)).await;
    assert_eq!(status.as_u16(), 202);
}

#[tokio::test]
async fn a_program_uses_a_tool() {
    let index = unique_name("mcp");
    let doc = format!("/{index}/_bulk?refresh=true");
    ok(
        "POST",
        &doc,
        Some("{\"index\":{\"_id\":\"1\"}}\n{\"n\":5}\n"),
    )
    .await;
    let name = served(json!({"type": "SearchIndexTool"})).await;
    let use_with = |arguments: Value| {
        let params = json!({"name": name, "arguments": arguments});
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": params})
    };
    let found = sent(&use_with(json!({"index": index, "query": {"size": 1}}))).await;
    let result = &found["result"];
    assert_eq!(
        (&result["isError"], &result["content"][0]["type"]),
        (&json!(false), &json!("text"))
    );
    let text = result["content"][0]["text"].as_str().expect("a text");
    let hit: Value = serde_json::from_str(text).expect("a hit");
    assert_eq!(hit["_source"], json!({"n": 5}));
    let failed = sent(&use_with(json!({"index": "nope", "query": {}}))).await;
    let error = json!({"code": -32603, "message": "no such index [nope]"});
    assert_eq!(failed["error"], error);
    let call =
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "nope"}});
    let error = sent(&call).await["error"].take();
    let wanted = (json!(-32602), json!("Tool not found: nope"));
    assert_eq!((&error["code"], &error["data"]), (&wanted.0, &wanted.1));
}
