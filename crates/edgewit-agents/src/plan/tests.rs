use rstest::rstest;

use super::*;
use crate::usage::Model;

const OPENAI: (&str, &str) = ("_llm_interface", "openai/v1/chat/completions");
const QUESTION_ASKED: (&str, &str) = ("question", "How many \"pumps\"?");

fn params(pairs: &[(&str, &str)]) -> Params {
    let pairs = pairs.iter();
    pairs
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

fn offers() -> Vec<Offer> {
    [("find", "Finds."), ("list", "Lists.")]
        .map(|(name, description)| Offer {
            name: name.to_owned(),
            description: description.to_owned(),
            attributes: Params::new(),
        })
        .into()
}

fn begin(asked: &[(&str, &str)], said: &[Said]) -> Result<Plan, Refusal> {
    let mut all = params(&[QUESTION_ASKED]);
    all.extend(params(asked));
    let now = |pattern: Option<&str>| format!("now as {}", pattern.unwrap_or("-"));
    Plan::new(all, said, &offers(), &now)
}

fn written(plan: Value) -> Map<String, Value> {
    Map::from_iter([("response".to_owned(), plan)])
}

fn hear(plan: &mut Plan, said: &str) -> Result<Turn, String> {
    plan.hear(&written(said.into())).map_err(|why| why.reason)
}

/// What another agent answers.
fn did(text: &str) -> Vec<Value> {
    vec![
        part("memory_id", "m2"),
        part("parent_interaction_id", "i2"),
        json!({"name": "response", "dataAsMap": {"response": text}}),
    ]
}

/// A plan with one step done.
fn begun(asked: &[(&str, &str)]) -> Plan {
    let mut plan = begin(asked, &[]).unwrap();
    let step = hear(&mut plan, r#"{"steps": ["look", "count"]}"#);
    assert_eq!(step, Ok(Turn::Do("look".to_owned())));
    assert_eq!(plan.learn("look", &did("two")).unwrap(), "two");
    plan
}

const TOOLS: &str = "In this environment, you have access to the tools listed below. Use these tools to create your plan, \
     and do not reference or use any tools not listed here.\nTool 1 - find: Finds.\n\nTool 2 - list: Lists.\n\nNo other \
     tools are available. Do not invent tools. Only use tools to create the plan.\n\n";
const REMEMBER: &str = "Remember: Respond only in JSON format following the required schema.";

#[test]
fn a_model_is_asked_for_a_plan() {
    let plan = begin(&[], &[]).unwrap();
    let wanted = format!(
        "{TOOLS} \n{} \nObjective: ```How many \"pumps\"?``` \n\n{REMEMBER}",
        PLANNER.1
    );
    assert_eq!(plan.params()["prompt"], wanted);
    let system = &plan.params()["system_prompt"];
    assert!(system.starts_with("# Investigation Planner Agent\n"));
    assert!(system.contains("\n# Response Format\n"));
    assert!(system.contains("## Critical Rules\n1. Do not use commas within individual steps"));
    assert!(system.contains("include a comprehensive report"));
    assert!(!system.contains("${"));
}

#[test]
fn a_model_plans_again_after_a_step() {
    let plan = begun(&[]);
    let done = "\n<step-1>\nlook\n</step-1>\n, \n<step-1-result>\ntwo\n</step-1-result>\n";
    let wanted = format!(
        "{TOOLS} \n{} \n\nObjective: ```How many \"pumps\"?```\n\nPrevious plan:\n[look, count] \n\nYou have currently \
         executed the following steps: \n[{done}] \n\n{} \n\n.{REMEMBER}",
        PLANNER.1, REFLECT.1
    );
    assert_eq!(plan.params()["prompt"], wanted);
}

#[test]
fn a_model_knows_what_was_said_before() {
    let said = [("a", "b"), ("unanswered", "")].map(|(question, answer)| Said {
        question: question.to_owned(),
        answer: answer.to_owned(),
    });
    let plan = begin(&[], &said).unwrap();
    let prompt = &plan.params()["prompt"];
    assert!(prompt.contains("You have currently executed the following steps: \n[a, b] \n\n"));
}

#[rstest]
#[case::first(
    "planner_prompt_template",
    "P ${parameters.planner_prompt}",
    "P p",
    false
)]
#[case::later(
    "reflect_prompt_template",
    "R ${parameters.reflect_prompt} ${parameters.steps}",
    "R r look, count",
    true
)]
fn prompts_are_changed(
    #[case] name: &str,
    #[case] template: &str,
    #[case] wanted: &str,
    #[case] is_later: bool,
) {
    let asked = [
        (name, template),
        ("planner_prompt", "p"),
        ("reflect_prompt", "r"),
    ];
    let plan = if is_later {
        begun(&asked)
    } else {
        begin(&asked, &[]).unwrap()
    };
    assert_eq!(plan.params()["prompt"], wanted);
}

#[rstest]
#[case::whole(&[("system_prompt", "S")], &["S"], &["# Response Format"])]
#[case::its_start(&[("system_prompt", "S"), ("planner_system_prompt_prefix", "I am")], &["I am\n# Instructions", "Example 1"], &["S\n", "comprehensive report"])]
#[case::the_result(&[("result_expand_and_override", "Be brief.")], &["execute more steps. Be brief.\n"], &["Example 1"])]
#[case::the_rules(&[("important_rules_expand", "4. Be kind")], &["pure JSON object\n4. Be kind\n", "Example 1"], &[])]
fn what_a_model_is_told_is_changed(
    #[case] asked: &[(&str, &str)],
    #[case] has: &[&str],
    #[case] lacks: &[&str],
) {
    let plan = begin(asked, &[]).unwrap();
    let system = &plan.params()["system_prompt"];
    assert!(has.iter().all(|text| system.contains(text)), "{system}");
    assert!(!lacks.iter().any(|text| system.contains(text)), "{system}");
}

#[test]
fn a_model_knows_the_time() {
    let asked = [("inject_datetime", "true"), ("datetime_format", "yyyy")];
    let plan = begin(&asked, &[]).unwrap();
    let time = "\n\nCurrent date and time: now as yyyy";
    assert!(plan.params()["prompt"].ends_with(time));
    assert!(plan.request("look")["system_prompt"].ends_with(time));
}

#[rstest]
#[case::a_step(r#"{"steps": ["a", "b"], "result": ""}"#, Turn::Do("a".to_owned()))]
#[case::a_step_that_is_no_text(r#"{"steps": [{"a": 1}]}"#, Turn::Do(r#"{"a":1}"#.to_owned()))]
#[case::an_answer(r#"{"steps": ["a"], "result": "two"}"#, Turn::Answer("two".to_owned()))]
#[case::among_words("Here:\n```json\n{\"result\": \"two\"}\n```\nDone", Turn::Answer("two".to_owned()))]
#[case::after_words("Here {\"result\": \"two\"} it is", Turn::Answer("two".to_owned()))]
fn a_plan_is_read(#[case] said: &str, #[case] wanted: Turn) {
    let mut plan = begin(&[], &[]).unwrap();
    assert_eq!(hear(&mut plan, said), Ok(wanted));
}

#[rstest]
#[case::words("no plan", "Failed to parse LLM output due to invalid JSON")]
#[case::other_fields(
    "{\"a\": 1}",
    "Missing required fields 'steps' and 'result' in JSON response"
)]
#[case::nothing(
    "{\"steps\": [], \"result\": \"\"}",
    "the plan has neither steps nor a result"
)]
fn no_plan_is_refused(#[case] said: &str, #[case] why: &str) {
    let mut plan = begin(&[], &[]).unwrap();
    assert_eq!(hear(&mut plan, said), Err(why.to_owned()));
}

#[test]
fn a_plan_is_found_in_the_answer_of_an_interface() {
    let said = json!({"choices": [{"message": {"content": "{\"result\": \"two\"}"}}], "id": "x"});
    let said: Map<String, Value> = serde_json::from_value(said).unwrap();
    let mut plan = begin(&[OPENAI], &[]).unwrap();
    assert_eq!(plan.interface(), Some(Interface::OpenAi));
    assert_eq!(plan.hear(&said).unwrap(), Turn::Answer("two".to_owned()));
    // The model that plans is not told about tools as one that uses them.
    assert!(!plan.params().contains_key("tool_configs"));
    let why = begin(&[], &[]).unwrap().hear(&said).unwrap_err().reason;
    assert_eq!(
        why,
        "llm_response_filter not found. Please provide the path to the model output."
    );
    let mut own = begin(&[("llm_response_filter", "$.id")], &[]).unwrap();
    let why = own.hear(&said).unwrap_err();
    assert_eq!(why.kind, "illegal_state_exception");
    assert_eq!(why.reason, "Failed to parse LLM output due to invalid JSON");
}

#[rstest]
#[case::no_number("x", "[max_steps] must be a number")]
fn a_request_is_refused(#[case] most: &str, #[case] why: &str) {
    let refused = begin(&[("max_steps", most)], &[]).unwrap_err();
    assert_eq!(refused.reason, why);
    let gemini = "gemini/v1beta/generatecontent";
    let refused = begin(&[("_llm_interface", gemini)], &[]).unwrap_err();
    let why = format!("Unsupported llm interface: {gemini}");
    assert_eq!((refused.status, refused.reason), (500, why));
    let nothing = Plan::new(Params::new(), &[], &[], &|_| String::new());
    assert_eq!(nothing.unwrap_err().reason, "[question] is missing");
}

#[test]
fn another_agent_is_asked_for_a_step() {
    let plan = begin(&[], &[]).unwrap();
    let mut asked = plan.request("look");
    let system = asked.remove("system_prompt").unwrap();
    assert!(system.starts_with("You are a precise and reliable executor agent"));
    let wanted = params(&[
        ("question", "look"),
        ("include_token_usage", "true"),
        ("max_iteration", "20"),
        ("message_history_limit", "10"),
    ]);
    assert_eq!(asked, wanted);
    let plan = begun(&[
        ("executor_system_prompt", "E"),
        ("executor_max_iterations", "3"),
        ("executor_message_history_limit", "4"),
    ]);
    let wanted = params(&[
        ("question", "count"),
        ("include_token_usage", "true"),
        ("system_prompt", "E"),
        ("max_iteration", "3"),
        ("message_history_limit", "4"),
        ("memory_id", "m2"),
    ]);
    assert_eq!(plan.request("count"), wanted);
}

/// The tools are told besides the prompt to a model with an interface, and in the prompt to others.
#[test]
fn a_model_with_an_interface_hears_only_the_step() {
    let plan = begin(&[OPENAI], &[]).unwrap();
    let asked = plan.request("look");
    assert_eq!(asked["prompt"], "look");
    assert_eq!(asked["llm_response_filter"], "$.choices[0].message.content");
}

#[rstest]
#[case::openai("openai/v1/chat/completions", false)]
#[case::claude("bedrock/converse/claude", true)]
fn a_summary_is_asked_for_when_it_can_be_read(#[case] interface: &str, #[case] is_asked: bool) {
    let mut plan = begin(&[("_llm_interface", interface)], &[]).unwrap();
    plan.learn("look", &did("two")).unwrap();
    assert_eq!(plan.summary().is_some(), is_asked);
}

#[test]
fn a_step_has_what_its_tools_brought() {
    let mut plan = begin(&[], &[]).unwrap();
    let info = json!({"find.output": ["x", {"a": 1}]});
    let answer = json!({"dataAsMap": {"response": "two", "additional_info": info}});
    let text = plan.learn("look", &[answer]).unwrap();
    let wanted =
        "two\n<step-traces>\n<find.output>\n[x, {\"a\":1}]\n</find.output>\n</step-traces>\n";
    assert_eq!(text, wanted);
}

#[test]
fn the_tokens_of_a_step_are_no_answer() {
    let mut plan = begin(&[], &[]).unwrap();
    let mut answer = did("two");
    answer.push(json!({"name": "token_usage", "dataAsMap": {"per_turn_usage": []}}));
    assert_eq!(plan.learn("look", &answer).unwrap(), "two");
}

#[test]
fn a_step_without_an_answer_is_refused() {
    let mut plan = begin(&[], &[]).unwrap();
    let why = plan.learn("look", &did("")[..2]).unwrap_err();
    assert_eq!(
        (why.status, why.kind, why.reason.as_str()),
        (
            500,
            "illegal_state_exception",
            "No valid response found in ReAct agent output"
        )
    );
}

#[test]
fn a_plan_ends_after_the_most_steps() {
    assert!(!begun(&[("max_steps", "2")]).is_over());
    let plan = begun(&[("max_steps", "1")]);
    assert!(plan.is_over());
    let asked = plan.summary().unwrap();
    let steps = "\n<step-1>\nlook\n</step-1>\n\n\n<step-1-result>\ntwo\n</step-1-result>\n";
    assert_eq!(
        asked["prompt"],
        format!("Objective: How many \"pumps\"?\n\nCompleted Steps:\n{steps}")
    );
    assert_eq!(asked["system_prompt"], include_str!("summary.txt"));
    let summary = written(" We looked. ".into());
    assert_eq!(
        plan.gave_up(Some(&summary)),
        "Max Steps Limit (1) Reached. Here's a summary of the steps completed so far:\n\nWe looked."
    );
    let nothing = written(" ".into());
    for summary in [None, Some(&nothing)] {
        assert_eq!(
            plan.gave_up(summary),
            "Max Steps Limit (1) Reached. Use memory_id with same task to restart. \n Last executed step: \n<step-1>\nlook\n\
             </step-1>\n, \n Last executed step result: \n<step-1-result>\ntwo\n</step-1-result>\n"
        );
    }
    let none = begin(&[("max_steps", "0")], &[]).unwrap();
    assert!(none.is_over() && none.summary().is_none());
    assert_eq!(
        none.gave_up(None),
        "Max Steps Limit (0) Reached. Use memory_id with same task to restart."
    );
}

#[test]
fn an_answer_says_where_it_is_kept() {
    let ids = vec![part("memory_id", "m1"), part("parent_interaction_id", "i1")];
    let mut usage = Usage::of(Model::default());
    let said = json!({"usage": {"total_tokens": 1}});
    usage.add(
        Some(Interface::OpenAi),
        &serde_json::from_value(said).unwrap(),
    );
    let parts = begun(&[]).parts(ids.clone(), "two", &usage);
    let mut kept = ids;
    kept.push(part("executor_agent_memory_id", "m2"));
    kept.push(part("executor_agent_parent_interaction_id", "i2"));
    kept.push(json!({"name": "response", "dataAsMap": {"response": "two"}}));
    assert_eq!(parts, kept);
    let parts = begun(&[("include_token_usage", "true")]).parts(Vec::new(), "two", &usage);
    assert_eq!(parts[3]["name"], "token_usage");
}
