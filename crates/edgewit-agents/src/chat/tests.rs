use rstest::rstest;

use super::*;
use crate::usage::Model;

fn params(pairs: &[(&str, &str)]) -> Params {
    let pairs = pairs.iter();
    pairs
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

fn begin(asked: &[(&str, &str)]) -> Result<Chat, Refusal> {
    let llm = Llm {
        model_id: "m".to_owned(),
        parameters: None,
    };
    let offers = ["find", "ListIndexTool"].map(|name| Offer {
        name: name.to_owned(),
        description: "does it".to_owned(),
        attributes: params(&[("input_schema", "{}")]),
    });
    let mut asked = params(asked);
    asked.insert("question".to_owned(), "Where?".to_owned());
    Chat::new(&llm, (asked, &[]), &offers, &|_| String::new())
}

fn hear(chat: &mut Chat, answer: Value) -> Next {
    chat.hear(&serde_json::from_value(answer).unwrap()).unwrap()
}

fn written(action: &str) -> Value {
    json!({"response": json!({"thought": "hm", "action": action, "action_input": {"a": 1}}).to_string()})
}

fn wants(tool: &str) -> Next {
    Next::Use {
        tool: tool.to_owned(),
        input: r#"{"a":1}"#.to_owned(),
    }
}

fn found(text: &str) -> Output {
    Output::Text(text.to_owned())
}

const OPENAI: (&str, &str) = ("_llm_interface", "openai/v1/chat/completions");
const CLAUDE: (&str, &str) = ("_llm_interface", "bedrock/converse/claude");

fn openai_call() -> Value {
    json!({"choices": [{"message": {"content": null, "tool_calls": [
        {"id": "c1", "function": {"name": "find", "arguments": "{\"a\":1}"}},
    ]}, "finish_reason": "tool_calls"}]})
}

#[test]
fn a_model_answers_at_once() {
    let mut chat = begin(&[]).unwrap();
    let next = hear(&mut chat, json!({"response": " There. "}));
    assert_eq!(next, Next::Answer("There.".to_owned()));
}

#[rstest]
#[case::by_its_name("find", Some("find"))]
#[case::in_other_letters("listindextool", Some("ListIndexTool"))]
#[case::among_words("the find tool", Some("find"))]
#[case::unknown("search", None)]
fn a_model_names_a_tool(#[case] name: &str, #[case] tool: Option<&str>) {
    let mut chat = begin(&[]).unwrap();
    let next = hear(&mut chat, written(name));
    match tool {
        Some(tool) => assert_eq!(next, wants(tool)),
        None => assert!(matches!(next, Next::Answer(text) if text.contains("search"))),
    }
}

#[test]
fn a_model_sees_what_a_tool_brought() {
    let mut chat = begin(&[]).unwrap();
    hear(&mut chat, written("find"));
    assert!(chat.last().contains("\"action\":\"find\""));
    assert!(
        chat.learn(Ok(found("it is here ${parameters.question}")), false)
            .unwrap()
    );
    assert_eq!(chat.last(), "it is here ${parameters.question}");
    let prompt = &chat.params()["prompt"];
    assert!(
        prompt.contains("it is here ${parameters.question}"),
        "{prompt}"
    );
    assert!(prompt.contains("find"), "{prompt}");
    assert!(!prompt.contains("${parameters.scratchpad}"), "{prompt}");
}

#[test]
fn a_model_with_an_interface_gets_messages() {
    let mut chat = begin(&[OPENAI]).unwrap();
    assert!(!chat.params().contains_key("_interactions"));
    assert_eq!(hear(&mut chat, openai_call()), wants("find"));
    chat.learn(Ok(found("here")), false).unwrap();
    let messages = chat.params()["_interactions"].strip_prefix(", ").unwrap();
    let messages: Vec<Value> = serde_json::from_str(&format!("[{messages}]")).unwrap();
    let answer = json!({"role": "tool", "tool_call_id": "c1", "content": "here"});
    assert_eq!(
        messages,
        [openai_call()["choices"][0]["message"].clone(), answer]
    );
}

#[rstest]
#[case::with_an_interface_whole(&[OPENAI], openai_call(), "inference_results")]
#[case::without_one_the_first_part(&[], written("find"), "first")]
fn a_model_sees_a_tool_that_brought_several_parts(
    #[case] asked: &[(&str, &str)],
    #[case] call: Value,
    #[case] start: &str,
) {
    let mut chat = begin(asked).unwrap();
    hear(&mut chat, call);
    let parts = ["first", "second"].map(|text| json!({"name": text, "result": text}));
    chat.learn(Ok(Output::Parts(parts.to_vec())), false)
        .unwrap();
    let last = chat.last();
    assert!(last.trim_start_matches("{\"").starts_with(start), "{last}");
    assert_eq!(last.contains("second"), start != "first", "{last}");
}

#[test]
fn a_model_is_told_why_a_tool_failed() {
    let mut chat = begin(&[OPENAI]).unwrap();
    hear(&mut chat, openai_call());
    chat.learn(Err("no".to_owned()), false).unwrap();
    assert_eq!(
        chat.last(),
        "Failed to run the tool find with the error message no."
    );
    assert!(chat.params()["_interactions"].contains("Tool find failed: no"));
}

#[rstest]
#[case::the_answer_is_the_last_turn("3", 3)]
#[case::a_run_of_a_tool_is_a_turn("2", 2)]
#[case::ten_unless_it_says_so("", 10)]
fn an_agent_gives_up(#[case] most: &str, #[case] turns: u32) {
    let asked: &[(&str, &str)] = if most.is_empty() {
        &[]
    } else {
        &[(MOST, most)]
    };
    let mut chat = begin(asked).unwrap();
    let mut taken = 0;
    loop {
        taken += 1;
        if hear(&mut chat, written("find")) == Next::GiveUp {
            break;
        }
        taken += 1;
        if !chat.learn(Ok(found("x")), false).unwrap() {
            break;
        }
    }
    assert_eq!(taken, turns);
    let start = format!("Agent reached maximum iterations ({turns}) without completing the task");
    assert_eq!(chat.gave_up(None), format!("{start}. Last thought: hm"));
    let summary = serde_json::from_value(json!({"response": " Found x. "})).unwrap();
    let wanted = format!("{start}. Here's a summary of the steps completed so far:\n\nFound x.");
    assert_eq!(chat.gave_up(Some(&summary)), wanted);
    let asked = chat.summary().unwrap();
    assert!(asked["prompt"].starts_with("Question: Where?\n\nCompleted Steps:\n"));
}

#[test]
fn a_summary_is_read_as_the_interface_has_it() {
    let chat = begin(&[CLAUDE]).unwrap();
    let said = json!({"output": {"message": {"content": [{"text": "Found x."}]}}});
    let summary = serde_json::from_value(said).unwrap();
    assert!(
        chat.gave_up(Some(&summary))
            .ends_with("so far:\n\nFound x.")
    );
    let empty = serde_json::from_value(json!({"response": " "})).unwrap();
    assert!(
        chat.gave_up(Some(&empty))
            .ends_with("without completing the task")
    );
}

#[rstest]
#[case::openai(&[OPENAI], false)]
#[case::claude(&[CLAUDE], true)]
#[case::none(&[], true)]
fn only_some_models_can_sum_up(#[case] asked: &[(&str, &str)], #[case] can: bool) {
    assert_eq!(begin(asked).unwrap().summary().is_some(), can);
}

#[rstest]
#[case::no_turns(&[(MOST, "0")], "[max_iteration] must be a positive number")]
#[case::no_number(&[(MOST, "x")], "[max_iteration] must be a positive number")]
#[case::unsupported(&[("mcp_connectors", "[]")], "[mcp_connectors] is not supported by Edgewit")]
#[case::unknown_interface(&[("_llm_interface", "x")], "Invalid _llm_interface")]
fn a_chat_is_refused(#[case] asked: &[(&str, &str)], #[case] why: &str) {
    assert_eq!(begin(asked).unwrap_err().reason, why);
}

#[test]
fn what_tools_brought_can_be_in_the_answer() {
    let mut chat = begin(&[]).unwrap();
    for text in ["x", "y"] {
        hear(&mut chat, written("find"));
        chat.learn(Ok(found(text)), true).unwrap();
    }
    let info = json!({"find.output": ["x", "y"]});
    assert_eq!(Value::from(chat.info().clone()), info);
    let parts = chat.parts(vec![json!("id")], "Yes", &Usage::default());
    let answer =
        json!({"name": "response", "dataAsMap": {"response": "Yes", "additional_info": info}});
    assert_eq!(parts, [json!("id"), answer]);
}

#[test]
fn every_step_can_be_in_the_answer() {
    let mut chat = begin(&[("verbose", "true")]).unwrap();
    hear(&mut chat, written("find"));
    chat.learn(Ok(found("x")), false).unwrap();
    let parts = chat.parts(Vec::new(), "Yes", &Usage::default());
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[1..], [part("response", "x"), part("response", "Yes")]);
}

#[rstest]
#[case::when_asked(&[OPENAI, ("include_token_usage", "true")], 2)]
#[case::not_otherwise(&[OPENAI], 1)]
fn the_tokens_can_be_in_the_answer(#[case] asked: &[(&str, &str)], #[case] parts: usize) {
    let chat = begin(asked).unwrap();
    let mut usage = Usage::of(Model::default());
    let said = serde_json::from_value(json!({"usage": {"total_tokens": 1}})).unwrap();
    usage.add(chat.interface(), &said);
    assert_eq!(chat.parts(Vec::new(), "Yes", &usage).len(), parts);
}

#[test]
fn a_parameter_can_be_set_for_later() {
    let mut chat = begin(&[]).unwrap();
    chat.set("notes", "x".to_owned());
    assert_eq!(chat.params()["notes"], "x");
}
