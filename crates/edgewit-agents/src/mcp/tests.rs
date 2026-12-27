use rstest::rstest;

use super::*;

fn answered(body: &Value) -> Value {
    match read(body.to_string().as_bytes(), "1.2.3") {
        Wish::Answer(answer) => answer,
        other => panic!("an answer: {other:?}"),
    }
}

#[rstest]
#[case::known("2025-06-18", "2025-06-18")]
#[case::the_first("2025-03-26", "2025-03-26")]
#[case::too_old("2024-11-05", "2025-11-25")]
fn a_client_is_welcome(#[case] wanted: &str, #[case] offered: &str) {
    let params = json!({"protocolVersion": wanted, "capabilities": {}});
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params});
    let answer = answered(&body);
    assert_eq!(
        (&answer["jsonrpc"], &answer["id"]),
        (&json!("2.0"), &json!(1))
    );
    assert_eq!(answer["result"]["protocolVersion"], offered);
    let server = json!({"name": "Edgewit", "version": "1.2.3"});
    assert_eq!(answer["result"]["serverInfo"], server);
    assert!(answer["result"]["capabilities"]["tools"].is_object());
}

#[rstest]
#[case::ping("ping", json!({}))]
#[case::prompts("prompts/list", json!({"prompts": []}))]
#[case::resources("resources/list", json!({"resources": []}))]
#[case::templates("resources/templates/list", json!({"resourceTemplates": []}))]
fn some_answers_need_no_tools(#[case] method: &str, #[case] result: Value) {
    let answer = answered(&json!({"jsonrpc": "2.0", "id": "a", "method": method}));
    assert_eq!(
        answer,
        json!({"jsonrpc": "2.0", "id": "a", "result": result})
    );
}

#[rstest]
#[case::another_method(json!({"id": 3, "method": "nope"}), json!(3), -32601, "Missing handler for request type: nope")]
#[case::no_params(json!({"id": 3, "method": "initialize"}), json!(3), -32602, "[params] is missing")]
#[case::an_answer(json!({"id": 3, "result": {}}), json!(null), -32603, "Internal server error: Unknown message type")]
#[case::an_error(json!({"id": 3, "error": {}}), json!(null), -32603, "Internal server error: Unknown message type")]
#[case::no_method(json!({"id": 3}), json!(null), -32700, "Parse error: neither a request nor a notification")]
#[case::several(json!([{"id": 2, "method": "ping"}]), json!(null), -32700, "Parse error: Failed to read value")]
#[case::a_number(json!(5), json!(null), -32700, "Parse error: Failed to read value")]
fn a_message_is_refused(
    #[case] body: Value,
    #[case] id: Value,
    #[case] code: i32,
    #[case] message: &str,
) {
    let error = json!({"code": code, "message": message});
    let wanted = json!({"jsonrpc": "2.0", "id": id, "error": error});
    assert_eq!(answered(&body), wanted);
}

#[rstest]
#[case::nothing("", "Parse error: empty body")]
#[case::no_json("{x", "Parse error: Failed to read value")]
fn a_text_is_refused(#[case] body: &str, #[case] message: &str) {
    let error = json!({"code": -32700, "message": message});
    let wanted = json!({"jsonrpc": "2.0", "id": null, "error": error});
    assert_eq!(read(body.as_bytes(), "1.2.3"), Wish::Answer(wanted));
}

#[test]
fn a_notification_gets_no_answer() {
    let told = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    assert_eq!(read(told.to_string().as_bytes(), "1.2.3"), Wish::Nothing);
}

#[test]
fn tools_are_wished_for() {
    let list = json!({"id": 1, "method": "tools/list"}).to_string();
    assert_eq!(read(list.as_bytes(), "1.2.3"), Wish::List { id: json!(1) });
    let params = json!({"name": "find", "arguments": {"a": [1]}});
    for (params, name, arguments) in [
        (params, "find", json!({"a": [1]})),
        (json!({}), "", json!({})),
    ] {
        let call = json!({"id": 2, "method": "tools/call", "params": params});
        let wanted = Wish::Call {
            id: json!(2),
            name: name.to_owned(),
            arguments: arguments.as_object().unwrap().clone(),
        };
        assert_eq!(read(call.to_string().as_bytes(), "1.2.3"), wanted);
    }
}

#[test]
fn tools_are_listed_with_what_they_take() {
    let offer = |name: &str, schema: Option<&str>| Offer {
        name: name.to_owned(),
        description: "d".to_owned(),
        attributes: schema
            .map(|text| ("input_schema".to_owned(), text.to_owned()))
            .into_iter()
            .collect(),
    };
    let schema = r#"{"type":"object","required":["index"]}"#;
    let offers = [offer("a", Some(schema)), offer("b", None)];
    let tools = json!([
        {"name": "a", "description": "d", "inputSchema": {"type": "object", "required": ["index"]}},
        {"name": "b", "description": "d", "inputSchema": {"type": "object"}},
    ]);
    let wanted = json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": tools}});
    assert_eq!(listed(&json!(1), &offers), wanted);
}

#[test]
fn a_call_is_answered() {
    let content = json!([{"type": "text", "text": "found"}]);
    let result = json!({"content": content, "isError": false});
    let wanted = json!({"jsonrpc": "2.0", "id": 1, "result": result});
    assert_eq!(called(&json!(1), Ok("found".to_owned())), wanted);
    let error = json!({"code": -32603, "message": "no such index [x]"});
    let wanted = json!({"jsonrpc": "2.0", "id": 1, "error": error});
    assert_eq!(
        called(&json!(1), Err("no such index [x]".to_owned())),
        wanted
    );
    let error = json!({"code": -32602, "message": "Unknown tool: x", "data": "Tool not found: x"});
    let wanted = json!({"jsonrpc": "2.0", "id": 1, "error": error});
    assert_eq!(unknown(&json!(1), "x"), wanted);
}
