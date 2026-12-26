use rstest::rstest;

use super::*;

fn agent(changes: &Value) -> Value {
    let mut body = json!({"name": "a", "type": "flow"});
    for (name, value) in changes.as_object().unwrap() {
        body[name] = value.clone();
    }
    body
}

fn refused(body: &Value) -> String {
    Agent::read(body, 1).unwrap_err().reason
}

#[test]
fn an_agent_is_read_and_shown() {
    let body = json!({
        "name": "a", "type": "conversational", "description": "d", "app_type": "chat",
        "llm": {"model_id": "m", "parameters": {"t": 0.5}},
        "tools": [{
            "type": "ListIndexTool", "name": "L", "description": "x", "parameters": {"a": 1, "b": {"c": true}},
            "attributes": {"input_schema": {"type": "object"}}, "config": {"q": "z"},
            "include_output_in_agent_response": true,
        }],
        "parameters": {"_llm_interface": "openai/v1/chat/completions"},
        "memory": {"type": "conversation_index", "window_size": 5},
    });
    let agent = Agent::read(&body, 7).unwrap();
    let mut shown = body;
    shown["llm"]["parameters"]["t"] = json!("0.5");
    shown["tools"][0]["parameters"] = json!({"a": "1", "b": "{\"c\":true}"});
    shown["tools"][0]["attributes"]["input_schema"] = json!("{\"type\":\"object\"}");
    shown["is_hidden"] = json!(false);
    shown["created_time"] = json!(7);
    shown["last_updated_time"] = json!(7);
    assert_eq!(agent.show(), shown);
    assert_eq!(agent.kind(), Ok(Kind::Conversational));
    assert_eq!(agent.tools()[0].name(), "L");
}

#[rstest]
#[case::no_name(json!({"name": null}), "Agent name can't be null")]
#[case::an_empty_name(json!({"name": " "}), "Agent name cannot be empty or exceed max length of 128 characters")]
#[case::a_long_name(json!({"name": "a".repeat(129)}), "Agent name cannot be empty or exceed max length of 128 characters")]
#[case::no_type(json!({"type": null}), "Agent type can't be null")]
#[case::another_type(json!({"type": "x"}), "Invalid Agent Type")]
#[case::a_type_that_edgewit_lacks(json!({"type": "ag_ui"}), "agents of type [ag_ui] are not supported by Edgewit")]
#[case::no_model(json!({"type": "conversational"}), "We need model information for the conversational agent type")]
#[case::no_model_to_plan(json!({"type": "plan_execute_and_reflect"}), "We need model information for the conversational agent type")]
#[case::a_model_without_an_id(json!({"llm": {}}), "model id is null")]
#[case::the_same_tool_twice(json!({"tools": [{"type": "A"}, {"type": "B", "name": "A"}]}), "Duplicate tool defined in agent configuration")]
#[case::a_tool_without_a_type(json!({"tools": [{"name": "A"}]}), "tool type is null")]
#[case::processors(json!({"tools": [{"type": "A", "parameters": {"output_processors": []}}]}), "[output_processors] is not supported by Edgewit")]
#[case::fixed_processors(json!({"tools": [{"type": "A", "config": {"output_processors": []}}]}), "[output_processors] is not supported by Edgewit")]
#[case::a_memory_without_a_type(json!({"memory": {}}), "agent name is null")]
#[case::another_interface(json!({"parameters": {"_llm_interface": "x"}}), "Invalid _llm_interface")]
#[case::a_model_of_its_own(json!({"model": {}}), "[model] is not supported by Edgewit")]
fn an_agent_is_refused(#[case] changes: Value, #[case] why: &str) {
    assert_eq!(refused(&agent(&changes)), why);
}

#[test]
fn a_name_can_have_128_characters() {
    assert!(Agent::read(&agent(&json!({"name": "ä".repeat(128)})), 1).is_ok());
}

#[rstest]
#[case::flow("flow", Kind::Flow)]
#[case::in_capitals("FLOW", Kind::Flow)]
#[case::in_a_conversation("conversational_flow", Kind::ConversationalFlow)]
fn an_agent_has_a_type(#[case] name: &str, #[case] kind: Kind) {
    let read = Agent::read(&agent(&json!({"type": name})), 1).unwrap();
    assert_eq!(read.kind(), Ok(kind));
    assert!(read.tools().is_empty());
}

#[test]
fn a_change_leaves_the_rest() {
    let given = json!({"description": "d", "tools": [{"type": "A"}], "app_type": "x", "parameters": {"p": 1}});
    let mut changed = Agent::read(&agent(&given), 1).unwrap();
    changed.update(&json!({}), 2).unwrap();
    let mut shown = agent(&given);
    shown["tools"][0]["include_output_in_agent_response"] = json!(false);
    shown["parameters"]["p"] = json!("1");
    shown["is_hidden"] = json!(false);
    shown["created_time"] = json!(1);
    shown["last_updated_time"] = json!(2);
    assert_eq!(changed.show(), shown);
    let all = json!({
        "name": "b", "type": "FLOW", "description": "e", "app_type": "y", "llm": {"model_id": "m"},
        "tools": [{"type": "B"}], "parameters": {"q": "2"}, "memory": {"type": "t"},
    });
    changed.update(&all, 3).unwrap();
    let shown = changed.show();
    for name in [
        "name",
        "description",
        "app_type",
        "llm",
        "parameters",
        "memory",
    ] {
        assert_eq!(shown[name], all[name], "{name}");
    }
    assert_eq!(shown["tools"][0]["type"], "B");
    assert_eq!(shown["type"], "flow");
}

#[rstest]
#[case::another_type(json!({"type": "conversational"}), "Agent type cannot be updated")]
#[case::no_name(json!({"name": ""}), "Agent name cannot be empty or exceed max length of 128 characters")]
#[case::unsupported(json!({"context_management": {}}), "[context_management] is not supported by Edgewit")]
fn a_change_is_refused(#[case] change: Value, #[case] why: &str) {
    let mut agent = Agent::read(&agent(&json!({})), 1).unwrap();
    assert_eq!(agent.update(&change, 2).unwrap_err().reason, why);
}

#[test]
fn a_request_gives_parameters_as_texts() {
    let body = json!({"parameters": {"a": "x", "b": ["y"], "c": 1}});
    let wanted = [("a", "x"), ("b", "[\"y\"]"), ("c", "1")];
    let wanted = wanted.map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(given(&body).unwrap(), Texts::from(wanted));
    assert_eq!(given(&json!({"parameters": {}})).unwrap(), Texts::new());
    let why = "Agent input data can not be empty.";
    assert_eq!(given(&json!({})).unwrap_err().reason, why);
}
