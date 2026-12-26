use edgewit_ml::Refusal;
use rstest::rstest;
use serde_json::{Value, json};

use super::{ask_facts, ask_summary, body, facts, listed, model, said};
use crate::{config::Config, entry::Entry, strategy::Strategy};

fn config(value: &Value) -> Config {
    Config::read(Some(value), &|| "0a1b2c3d".to_owned()).expect("a configuration")
}

fn strategy(value: &Value) -> Strategy {
    Strategy::read(value).expect("a strategy")
}

fn entry() -> Entry {
    let message = json!({"role": "user", "content": [{"type": "text", "text": "I like tea"}]});
    Entry::read(&json!({"messages": [message]})).expect("an entry")
}

const TOLD: &str = r#"{"role":"user","content":[{"text":"I like tea","type":"text"}]}"#;

#[test]
fn a_model_is_asked_for_a_summary() {
    let asked = ask_summary(&config(&json!({})), &entry().messages);
    let expected = format!(
        "Summarize the following conversation in no more than 10 words:\n```json\n[{TOLD}]\n```"
    );
    assert_eq!(asked["user_prompt"], expected);
    assert_eq!(asked["max_summary_size"], "10");
    let system = &asked["system_prompt"];
    assert!(system.starts_with("You are a helpful assistant. Your task is to summarize"));
}

#[test]
fn a_container_says_how_to_sum_up() {
    let own =
        json!({"max_summary_size": 3, "system_prompt": "Be short", "user_prompt": "x", "k": true});
    let asked = ask_summary(
        &config(&json!({"parameters": {"session": own}})),
        &entry().messages,
    );
    assert!(asked["user_prompt"].contains("in no more than 3 words"));
    let rest = ["max_summary_size", "system_prompt", "k"].map(|name| asked[name].as_str());
    assert_eq!(rest, ["3", "Be short", "true"]);
}

#[rstest]
#[case::facts(
    "SEMANTIC",
    "You are a universal semantic fact extraction agent",
    "Respond NOW"
)]
#[case::preferences("USER_PREFERENCE", "USER PREFERENCE", "Return ONLY ONE LINE")]
#[case::a_summary("SUMMARY", "You are a summary generator", "Respond NOW")]
fn each_strategy_has_a_prompt(#[case] sort: &str, #[case] system: &str, #[case] last: &str) {
    let asked = ask_facts(&strategy(&json!({"type": sort})), &entry().messages).expect("a prompt");
    let user = &asked["user_prompt"];
    let begin = "Analyze the following conversation and extract information:\n```json\n[";
    assert!(user.starts_with(&format!("{begin}{TOLD},")), "{user}");
    assert!(user.contains(last), "{user}");
    assert!(
        asked["system_prompt"].contains(system),
        "{}",
        asked["system_prompt"]
    );
}

#[rstest]
#[case::says_how(r#"Answer in JSON with "facts""#, true)]
#[case::says_no_format(r#"Answer with "facts""#, false)]
#[case::says_no_name("Answer in JSON", false)]
fn a_prompt_of_ones_own_says_how_to_answer(#[case] prompt: &str, #[case] is_right: bool) {
    let strategy =
        strategy(&json!({"type": "SEMANTIC", "configuration": {"system_prompt": prompt}}));
    let asked = ask_facts(&strategy, &[]);
    let reason = "Custom prompt must specify JSON response format with 'facts' array";
    let expected = if is_right {
        Ok(prompt.to_owned())
    } else {
        Err(Refusal::bad(reason))
    };
    assert_eq!(asked.map(|asked| asked["system_prompt"].clone()), expected);
}

#[test]
fn a_strategy_can_have_its_own_model() {
    let container = config(&json!({"llm_id": "l"}));
    assert_eq!(
        model(&container, &strategy(&json!({}))).as_deref(),
        Some("l")
    );
    let own = strategy(&json!({"configuration": {"llm_id": "own"}}));
    assert_eq!(model(&container, &own).as_deref(), Some("own"));
}

fn answer(data: &Value) -> Value {
    json!({"inference_results": [{"output": [{"dataAsMap": data}]}]})
}

#[rstest]
#[case::where_bedrock_has_it(
    json!({}), json!({}), json!({"output": {"message": {"content": [{"text": "hi"}]}}})
)]
#[case::where_the_container_says(
    json!({"llm_result_path": "$.a"}), json!({}), json!({"a": "hi"})
)]
#[case::where_the_strategy_says(
    json!({"llm_result_path": "$.a"}), json!({"llm_result_path": "$.b"}), json!({"a": 1, "b": "hi"})
)]
fn an_answer_has_a_text(#[case] container: Value, #[case] own: Value, #[case] data: Value) {
    let container = config(&json!({"parameters": container}));
    let strategy = strategy(&json!({"configuration": own}));
    let found = said(&container, Some(&strategy), &answer(&data));
    assert_eq!(found.as_deref(), Ok("hi"));
}

#[test]
fn an_answer_without_the_text() {
    let container = config(&json!({"parameters": {"llm_result_path": "$.a"}}));
    let refused = said(&container, None, &answer(&json!({"b": 1}))).expect_err("nothing");
    let expected = "LLM predict result cannot be extracted with current llm_result_path with reason: No results for path: $.a. Please";
    assert!(refused.reason.starts_with(expected), "{}", refused.reason);
}

#[rstest]
#[case::some(r#"{"facts": ["a", 1]}"#, Some(vec!["a", "1"]))]
#[case::with_words_around("Here:\n```json\n{\"facts\": [\"a\"]}\n```", Some(vec!["a"]))]
#[case::none(r#"{"facts": []}"#, Some(vec![]))]
#[case::not_named("{}", Some(vec![]))]
#[case::no_json("I know nothing", None)]
#[case::no_list(r#"{"facts": "a"}"#, None)]
#[case::no_text(r#"{"facts": [{"a": 1}]}"#, None)]
#[case::nothing_in_the_list(r#"{"facts": [null]}"#, None)]
fn an_answer_has_facts(#[case] said: &str, #[case] expected: Option<Vec<&str>>) {
    let found = facts(said).ok();
    let expected = expected.map(|facts| facts.into_iter().map(str::to_owned).collect::<Vec<_>>());
    assert_eq!(found, expected);
}

#[test]
fn an_answer_that_is_none_says_what_was_asked() {
    let refused = listed("no", "facts").expect_err("nothing");
    assert_eq!(refused.reason, "The model did not answer with [facts]");
}

#[test]
fn a_model_gets_parameters() {
    let asked = super::asked("s", "u".to_owned());
    let expected = json!({"parameters": {"system_prompt": "s", "user_prompt": "u"}});
    assert_eq!(body(&asked), expected);
}
