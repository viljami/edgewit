use rstest::rstest;

use super::*;
use crate::interface::Interface;

fn params(pairs: &[(&str, &str)]) -> Params {
    let pairs = pairs.iter();
    pairs
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

fn said() -> Vec<Said> {
    [("Who?", "\"Me\""), ("Still there?", ""), ("Why?", "So")]
        .map(|(question, answer)| Said {
            question: question.to_owned(),
            answer: answer.to_owned(),
        })
        .to_vec()
}

fn llm(own: &[(&str, &str)]) -> Llm {
    Llm {
        model_id: "m".to_owned(),
        parameters: Some(params(own)),
    }
}

fn time(pattern: Option<&str>) -> String {
    format!("now as {}", pattern.unwrap_or("usual"))
}

fn find() -> Offer {
    Offer {
        name: "find".to_owned(),
        description: "finds it".to_owned(),
        attributes: Params::new(),
    }
}

#[test]
fn what_was_said_is_text() {
    let mut params = Params::new();
    remember(&mut params, &said());
    let history = &params["chat_history"];
    assert!(history.starts_with("Human:CONVERSATION HISTORY WITH AI ASSISTANT\n"));
    assert!(
        history.ends_with("asc order:\nHuman:Who?\nAssistant:\"Me\"\nHuman:Why?\nAssistant:So\n")
    );
}

#[test]
fn what_was_said_can_begin_otherwise() {
    let mut params = params(&[("prompt.chat_history_prefix", "Before: ")]);
    remember(&mut params, &said()[2..]);
    assert_eq!(params["chat_history"], "Before: Human:Why?\nAssistant:So\n");
}

#[test]
fn what_was_said_is_messages_for_an_interface() {
    let mut params = Params::new();
    Interface::OpenAi.configure(&mut params);
    remember(&mut params, &said());
    let wanted = r#"{"role":"user","content":"Who?"}, {"role":"assistant","content":"\"Me\""}, {"role":"user","content":"Why?"}, {"role":"assistant","content":"So"}, "#;
    assert_eq!(params["_chat_history"], wanted);
    assert_eq!(params["chat_history"], wanted);
}

#[test]
fn nothing_said_is_no_history() {
    let mut params = Params::new();
    remember(&mut params, &said()[1..2]);
    assert_eq!(params, Params::new());
}

#[rstest]
#[case::those_of_the_model(&[("a", "1")], &[], "a", "1")]
#[case::a_request_wins(&[("a", "1")], &[("a", "2")], "a", "2")]
#[case::what_a_model_is(&[], &[], SYSTEM, "You are a helpful assistant.")]
#[case::unless_it_says_so(&[(SYSTEM, "S")], &[], SYSTEM, "S")]
#[case::the_kind_of_agent(&[], &[], "agent_type", "chat")]
#[case::where_it_stops(&[], &[], "stop", STOP)]
#[case::the_time(&[("inject_datetime", "true")], &[], SYSTEM, "You are a helpful assistant.\n\nCurrent date and time: now as usual")]
#[case::the_time_in_its_own_words(&[("inject_datetime", "true"), (SYSTEM, "S"), ("datetime_format", "HH")], &[], SYSTEM, "S\n\nCurrent date and time: now as HH")]
fn a_model_is_asked_with(
    #[case] own: &[(&str, &str)],
    #[case] asked: &[(&str, &str)],
    #[case] name: &str,
    #[case] value: &str,
) {
    let found = parameters(&llm(own), params(asked), &time);
    assert_eq!(found[name], value);
}

#[rstest]
#[case::without_a_system_prompt(&[], true)]
#[case::with_one(&[(SYSTEM, "S")], false)]
fn the_time_is_also_in_the_prompt(#[case] own: &[(&str, &str)], #[case] has: bool) {
    let asked = params(&[("inject_datetime", "true")]);
    let found = parameters(&llm(own), asked, &time);
    assert_eq!(found[PREFIX].contains("now as usual"), has);
}

#[test]
fn a_prompt_explains_the_tools() {
    let mut params = parameters(&llm(&[]), params(&[(QUESTION, "Where?")]), &time);
    let prompt = compose(&mut params, &[find(), find()]).unwrap();
    let tools = "You have access to the following tools defined in <tools>: \n<tools>\n\
                 <tool>\nfind: finds it\n</tool>\n<tool>\nfind: finds it\n</tool>\n</tools>\n";
    assert!(prompt.contains(tools), "{prompt}");
    assert!(prompt.contains("find, find"), "{prompt}");
    assert!(prompt.contains("Where?"), "{prompt}");
    assert!(prompt.contains("${parameters.scratchpad}"), "{prompt}");
    assert!(prompt.starts_with("\n\nHuman:"), "{prompt}");
    assert!(prompt.ends_with("\n\nHuman: follow RESPONSE FORMAT INSTRUCTIONS\n\nAssistant:"));
    assert!(!prompt.contains("${parameters.tool"), "{prompt}");
}

#[test]
fn an_agent_can_have_its_own_prompt() {
    let own = params(&[
        (
            PROMPT,
            "${parameters.question} ${parameters.tool_descriptions}${parameters.context} ${parameters.x}",
        ),
        (QUESTION, "Where?"),
        ("agent.tools.prefix", "["),
        ("agent.tools.suffix", "]"),
        ("agent.tools.tool.prefix", "("),
        ("agent.tools.tool.suffix", ")"),
    ]);
    let prompt = compose(&mut own.clone(), &[find()]).unwrap();
    assert_eq!(prompt, "Where? [(find: finds it)] ${parameters.x}");
}

#[test]
fn a_model_with_an_interface_is_told_otherwise() {
    let mut params = params(&[(
        PROMPT,
        "<${parameters.tool_descriptions}${parameters.tool_names}>",
    )]);
    Interface::OpenAi.configure(&mut params);
    assert_eq!(compose(&mut params, &[find()]).unwrap(), "<>");
    assert!(params["_tools"].contains("finds it"));
}

#[test]
fn a_prompt_that_leads_back_to_itself_is_refused() {
    let mut params = params(&[(PROMPT, "${parameters.a}"), ("a", "${parameters.a}")]);
    assert!(compose(&mut params, &[]).is_err());
}

#[test]
fn a_summary_is_asked_for() {
    let steps = ["one", "two"].map(str::to_owned);
    let found = summary(&params(&[(QUESTION, "Where?"), ("a", "1")]), &steps);
    assert_eq!(
        found[PROMPT],
        "Question: Where?\n\nCompleted Steps:\none\ntwo"
    );
    assert!(found[SYSTEM].ends_with("Your only task is to summarize the message."));
    assert_eq!(found["a"], "1");
}
