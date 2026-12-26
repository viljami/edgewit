use super::*;

fn served(body: &Value) -> Served {
    Served::read(body, 5).unwrap()
}

#[test]
fn a_tool_is_read_and_shown() {
    let mut body = json!({
        "type": "SearchIndexTool", "name": "find", "description": "d", "parameters": {"index": ["a"]},
        "attributes": {"input_schema": {"type": "object"}},
    });
    let tool = served(&body);
    let given = tool.tool().unwrap();
    assert_eq!(
        (given.kind.as_str(), given.name()),
        ("SearchIndexTool", "find")
    );
    assert_eq!(given.parameters.unwrap()["index"], r#"["a"]"#);
    assert_eq!(
        given.attributes.unwrap()["input_schema"],
        r#"{"type":"object"}"#
    );
    body["create_time"] = json!(5);
    assert_eq!(tool.show(), body);
}

#[test]
fn a_change_leaves_the_rest() {
    let mut tool = served(&json!({
        "type": "SearchIndexTool", "name": "find", "description": "d",
        "parameters": {"index": "a", "q": {"x": 1, "y": 2}},
    }));
    let change = json!({
        "name": "find", "type": "ListIndexTool", "parameters": {"q": {"y": 3}, "k": 1},
        "attributes": {"strict": true},
    });
    tool.update(&change, 9).unwrap();
    let wanted = json!({
        "type": "SearchIndexTool", "name": "find", "description": "d",
        "parameters": {"index": "a", "q": {"x": 1, "y": 3}, "k": 1},
        "attributes": {"strict": true}, "create_time": 5, "last_update_time": 9,
    });
    assert_eq!(tool.show(), wanted);
    tool.update(&json!({"description": "e"}), 10).unwrap();
    assert_eq!(tool.description.as_deref(), Some("e"));
}

#[test]
fn a_tool_is_refused() {
    let refused = |body: &Value| Served::read(body, 5).unwrap_err().reason;
    assert_eq!(refused(&json!({"name": "x"})), "type field required");
    let processors = json!({"type": "A", "name": "x", "parameters": {"output_processors": []}});
    let why = "[output_processors] is not supported by Edgewit";
    assert_eq!(refused(&processors), why);
    let refusal = Served::named(&json!({"type": "A"})).unwrap_err();
    assert_eq!(refusal.reason, "name field required");
}
