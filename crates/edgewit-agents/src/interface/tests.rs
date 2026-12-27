use rstest::rstest;

use super::*;

fn params(pairs: &[(&str, &str)]) -> Params {
    let pairs = pairs.iter();
    pairs
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

fn configured(name: &str) -> Params {
    let mut params = params(&[(INTERFACE, name)]);
    let interface = Interface::of(&params).unwrap().unwrap();
    interface.configure(&mut params);
    params
}

fn find() -> Offer {
    Offer {
        name: "find".to_owned(),
        description: "finds \"it\"".to_owned(),
        attributes: params(&[(
            "input_schema",
            r#"{"additionalProperties":false,"properties":{"a":{"additionalProperties":false,"items":{"additionalProperties":false},"type":"array"}},"type":"object"}"#,
        )]),
    }
}

#[rstest]
#[case::openai("openai/v1/chat/completions", Some(Interface::OpenAi))]
#[case::in_capitals(" OpenAI/v1/chat/completions ", Some(Interface::OpenAi))]
#[case::claude("bedrock/converse/claude", Some(Interface::Claude))]
#[case::deepseek("bedrock/converse/deepseek_r1", Some(Interface::DeepSeek))]
#[case::gemini("gemini/v1beta/generatecontent", Some(Interface::Gemini))]
#[case::empty("", None)]
fn an_interface_is_found_by_its_name(#[case] name: &str, #[case] found: Option<Interface>) {
    assert_eq!(Interface::of(&params(&[(INTERFACE, name)])).unwrap(), found);
}

#[test]
fn an_interface_that_there_is_not_is_refused() {
    assert_eq!(Interface::of(&Params::new()).unwrap(), None);
    let refusal = Interface::of(&params(&[(INTERFACE, "x")])).unwrap_err();
    assert_eq!(refusal.reason, "Invalid _llm_interface");
}

#[rstest]
#[case::openai(
    "openai/v1/chat/completions",
    "$.choices[0].message.tool_calls",
    "tool_calls"
)]
#[case::claude(
    "bedrock/converse/claude",
    "$.output.message.content[*].toolUse",
    "tool_use"
)]
#[case::deepseek("bedrock/converse/deepseek_r1", "_llm_response.tool_calls", "tool_use")]
#[case::gemini(
    "gemini/v1beta/generatecontent",
    "$.candidates[0].content.parts[*].functionCall",
    "N/A"
)]
fn an_interface_says_where_calls_are(#[case] name: &str, #[case] calls: &str, #[case] end: &str) {
    let params = configured(name);
    assert_eq!(
        (params[CALLS].as_str(), params[END_CALL].as_str()),
        (calls, end)
    );
    assert!(params[RAW].contains("_interactions"));
}

#[test]
fn an_interface_wins_over_parameters_but_for_the_raw_ones() {
    let mut params = params(&[(CALLS, "x"), (RAW, "mine")]);
    Interface::OpenAi.configure(&mut params);
    assert_eq!(params[CALLS], "$.choices[0].message.tool_calls");
    assert_eq!(params[RAW], "mine");
}

#[rstest]
#[case::openai(
    "openai/v1/chat/completions",
    json!({"role": "tool", "tool_call_id": "c1", "content": "a \"b\" ${parameters.x}"})
)]
#[case::claude(
    "bedrock/converse/claude",
    json!({"role": "user", "content": [{"toolResult": {"toolUseId": "c1", "content": [{"text": "a \"b\" ${parameters.x}"}]}}]})
)]
#[case::deepseek(
    "bedrock/converse/deepseek_r1",
    json!({"role": "user", "content": [{"text": "{\"tool_call_id\":\"c1\",\"tool_result\":{\"text\":\"a \\\"b\\\" ${parameters.x}\"}}"}]})
)]
#[case::gemini(
    "gemini/v1beta/generatecontent",
    json!({"role": "user", "parts": [{"functionResponse": {"name": "c1", "response": {"text": "a \"b\" ${parameters.x}"}}}]})
)]
fn the_outcome_of_a_call_is_a_message(#[case] name: &str, #[case] message: Value) {
    let written = outcome(&configured(name), "c1", "a \"b\" ${parameters.x}").unwrap();
    let written: Value = serde_json::from_str(&written.unwrap()).unwrap();
    assert_eq!(written, message);
}

#[test]
fn without_an_interface_the_outcome_is_no_message() {
    assert_eq!(outcome(&Params::new(), "c1", "a").unwrap(), None);
}

#[rstest]
#[case::several("${a.x} and ${a.y}", "1 and ${a.x}")]
#[case::unknown("${a.z} ${b.x}", "${a.z} ${b.x}")]
#[case::open("${a.x", "${a.x")]
fn placeholders_are_replaced_once(#[case] template: &str, #[case] text: &str) {
    let values =
        [("x", "1"), ("y", "${a.x}")].map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(replaced(template, "${a.", &values), text);
}

#[test]
fn tools_are_offered_as_the_interface_writes_them() {
    let mut params = configured("openai/v1/chat/completions");
    offer(&mut params, &[find(), find()]).unwrap();
    let tools: Vec<Value> = serde_json::from_str(&format!("[{}]", params[TOOLS])).unwrap();
    assert_eq!(tools.len(), 2);
    let function = &tools[0]["function"];
    assert_eq!(
        (&function["name"], &function["description"]),
        (&json!("find"), &json!("finds \"it\""))
    );
    assert_eq!(function["parameters"]["additionalProperties"], false);
    assert_eq!(function["strict"], false);
    assert!(params[TOOL_CONFIGS].contains("${parameters._tools:-}"));
}

#[test]
fn some_models_get_a_plain_schema() {
    let mut params = configured("gemini/v1beta/generatecontent");
    offer(&mut params, &[find()]).unwrap();
    let tool: Value = serde_json::from_str(&params[TOOLS]).unwrap();
    let schema = json!({"type": "object", "properties": {"a": {"type": "array", "items": {}}}});
    assert_eq!(tool["parameters"], schema);
}

#[test]
fn no_tools_are_no_list_of_tools() {
    let mut params = configured("openai/v1/chat/completions");
    offer(&mut params, &[]).unwrap();
    assert_eq!(
        (params[TOOLS].as_str(), params[TOOL_CONFIGS].as_str()),
        ("", "")
    );
    let mut without = Params::new();
    offer(&mut without, &[find()]).unwrap();
    assert_eq!(without, Params::new());
}
