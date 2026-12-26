//! The MCP server (ADR 0352), with the answers of OpenSearch 3.10.1.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::setup::{App, app, reason};

const API: &str = "/_plugins/_ml/mcp";

/// Turns the server on.
async fn start(app: &App) {
    let on = json!({"persistent": {"plugins.ml_commons.mcp_server_enabled": true}});
    app.done("PUT /_cluster/settings", on).await;
}

/// Two pumps, and a server with the tools `list` and `find`.
#[fixture]
async fn served(#[future(awt)] app: App) -> App {
    start(&app).await;
    for id in ["1", "2"] {
        let request = format!("PUT /pumps/_doc/{id}?refresh=true");
        let (status, _) = app.call(&request, Some(json!({"n": id}))).await;
        assert_eq!(status, 201);
    }
    let tools = json!({"tools": [
        {"type": "ListIndexTool", "name": "list"},
        {"type": "SearchIndexTool", "name": "find", "description": "Finds pumps", "parameters": {"index": "pumps"}},
    ]});
    let made = app
        .done(&format!("POST {API}/tools/_register"), tools)
        .await;
    let nodes = made.as_object().expect("nodes");
    assert!(nodes.values().all(|node| *node == json!({"created": true})));
    app
}

/// The answer to a request of `method`.
async fn ask(app: &App, method: &str, params: Value) -> Value {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let answer = app.done(&format!("POST {API}"), body).await;
    assert_eq!(
        (&answer["jsonrpc"], &answer["id"]),
        (&json!("2.0"), &json!(1))
    );
    answer
}

#[rstest]
#[tokio::test]
async fn a_program_uses_tools(#[future(awt)] served: App) {
    let params = json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "c", "version": "1"}});
    let hello = ask(&served, "initialize", params).await;
    assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
        hello["result"]["serverInfo"]["version"],
        env!("CARGO_PKG_VERSION")
    );
    let told = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let (status, answer) = served.call(&format!("POST {API}"), Some(told)).await;
    assert_eq!((status, answer), (202, json!("")));
    let tools = ask(&served, "tools/list", json!({})).await["result"]["tools"].take();
    let find = &tools[0];
    assert_eq!(
        (&find["name"], &find["description"]),
        (&json!("find"), &json!("Finds pumps"))
    );
    assert_eq!(find["inputSchema"]["required"], json!(["index", "query"]));
    assert_eq!(tools[1]["name"], "list");
    let arguments = json!({"query": {"query": {"ids": {"values": ["2"]}}}});
    let call = json!({"name": "find", "arguments": arguments});
    let found = ask(&served, "tools/call", call).await["result"].take();
    assert_eq!(found["isError"], false);
    let text = found["content"][0]["text"].as_str().expect("a text");
    let hit: Value = serde_json::from_str(text).expect("a hit");
    assert_eq!(hit["_source"], json!({"n": "2"}));
}

#[rstest]
#[case::another_tool(json!({"name": "nope"}), -32602, "Unknown tool: nope")]
#[case::another_index(json!({"name": "find", "arguments": {"index": "nope", "query": {}}}), -32603, "no such index [nope]")]
#[case::no_query(json!({"name": "find", "arguments": {}}), -32603, "SearchIndexTool's two parameters: index and query are required and should be in valid format. Missing: 'query'")]
#[tokio::test]
async fn a_call_fails(
    #[future(awt)] served: App,
    #[case] params: Value,
    #[case] code: i32,
    #[case] why: &str,
) {
    let error = ask(&served, "tools/call", params).await["error"].take();
    assert_eq!(
        (&error["code"], &error["message"]),
        (&json!(code), &json!(why))
    );
}

#[rstest]
#[tokio::test]
async fn tools_are_changed_and_removed(#[future(awt)] mut served: App) {
    let change =
        json!({"tools": [{"name": "find", "description": "x", "parameters": {"index": "nope"}}]});
    served
        .done(&format!("POST {API}/tools/_update"), change)
        .await;
    served
        .done(&format!("POST {API}/tools/_remove"), json!(["list"]))
        .await;
    served.server = crate::serve(&served.data);
    start(&served).await;
    let tools = served.seen(&format!("{API}/tools/_list")).await["tools"].take();
    let tools = tools.as_array().expect("a list");
    assert_eq!(tools.len(), 1);
    assert_eq!(
        (&tools[0]["name"], &tools[0]["description"]),
        (&json!("find"), &json!("x"))
    );
    let call = json!({"name": "find", "arguments": {"query": {}}});
    let answer = ask(&served, "tools/call", call).await;
    assert_eq!(answer["error"]["message"], "no such index [nope]");
}

#[rstest]
#[tokio::test]
async fn the_server_does_not_talk_first(#[future(awt)] served: App) {
    let (status, _) = served.call(&format!("GET {API}"), None).await;
    assert_eq!(status, 405);
}

#[rstest]
#[tokio::test]
async fn there_is_no_server_until_somebody_wants_one(#[future(awt)] app: App) {
    let why = "The MCP server is not enabled. To enable, please update the setting plugins.ml_commons.mcp_server_enabled";
    for request in [
        "POST ",
        "GET /tools/_list",
        "POST /tools/_register",
        "POST /tools/_update",
        "POST /tools/_remove",
    ] {
        let request = request.replacen(' ', &format!(" {API}"), 1);
        let (status, answer) = app.call(&request, Some(json!({}))).await;
        assert_eq!((status, reason(&answer)), (500, why), "{request}");
    }
}
