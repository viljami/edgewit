use rstest::rstest;

use super::*;

fn params(pairs: &[(&str, &str)]) -> Params {
    let pairs = pairs.iter();
    pairs
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

fn question(more: &[(&str, &str)]) -> Question {
    let mut given = params(&[("question", "what leaks"), ("index_name", "pumps")]);
    given.extend(params(more));
    Question::new(&given).expect("a question")
}

fn asked(made: &[(&str, &str)], more: &[(&str, &str)], sample: Option<&Value>) -> Params {
    let planner = Planner::new(&params(made)).expect("a tool");
    let mappings = json!({"_doc": {"properties": {}}});
    let sample = sample.and_then(Value::as_object);
    planner.asked(question(more), None, (&mappings, sample), "noon")
}

const CHOICE: &str = r#"[{"template_id": "t", "template_description": "d"}]"#;

#[rstest]
#[case::kind(&[("generation_type", "x")], "Invalid generation type: x. The current supported types are llmGenerated and user_templates.")]
#[case::no_templates(&[("generation_type", "user_templates")], "search_templates field is required when generation_type is 'user_templates'")]
#[case::no_id(&[("generation_type", "user_templates"), ("search_templates", r#"[{"template_description": "d"}]"#)], "search_templates field entries must have a template_id")]
#[case::no_description(&[("generation_type", "user_templates"), ("search_templates", r#"[{"template_id": "t", "template_description": " "}]"#)], "search_templates field entries must have a template_description")]
fn a_tool_is_checked(#[case] made: &[(&str, &str)], #[case] why: &str) {
    let refused = Planner::new(&params(made)).expect_err("a refusal");
    assert_eq!(refused.reason, why);
}

#[rstest]
#[case::no_question(&[("index_name", "pumps")])]
#[case::no_index(&[("question", "q")])]
fn a_question_needs_an_index(#[case] read: &[(&str, &str)]) {
    let refused = Question::new(&params(read)).expect_err("a refusal");
    let why = "Validation error: missing or empty required parameters — index_name, question.";
    assert_eq!(refused.reason, why);
}

#[test]
fn a_model_sees_the_index_and_a_document() {
    let long = "ä".repeat(251);
    let sample = json!({"n": 1, "t": long, "s": "ö".repeat(250)});
    let told = asked(
        &[],
        &[("query_fields", r#"["t"]"#), ("_tools", "x")],
        Some(&sample),
    );
    assert_eq!(told["question"], "what leaks");
    assert_eq!(told["index_mapping"], r#""{\"_doc\":{\"properties\":{}}}""#);
    assert_eq!(told["current_time"], r#""noon""#);
    assert_eq!(told["query_fields"], r#""[\"t\"]""#);
    assert_eq!(told["fallback_query"], ALL);
    assert_eq!(told["template"], include_str!("template.txt"));
    assert_eq!(told["user_prompt"], include_str!("user.txt"));
    assert!(!told.contains_key("_tools"));
    let shown: String = serde_json::from_str(&told["sample_document"]).expect("a text");
    let shown: Value = serde_json::from_str(&shown).expect("a document");
    let cut = format!("[truncated]{}", "ä".repeat(250));
    assert_eq!(shown, json!({"n": "1", "t": cut, "s": "ö".repeat(250)}));

    let own = [
        ("query_planner_system_prompt", "Else {{FALLBACK_QUERY}}."),
        ("query_planner_user_prompt", "u"),
    ];
    let told = asked(&[("fallback_query", "{\"a\":1}")], &own, Some(&json!({})));
    assert_eq!(told["system_prompt"], r#"Else {\"a\":1}."#);
    assert_eq!(told["user_prompt"], "u");
    assert_eq!(told["sample_document"], "null");
}

#[test]
fn a_model_chooses_among_stored_templates() {
    let made = params(&[
        ("generation_type", "user_templates"),
        ("search_templates", CHOICE),
    ]);
    let planner = Planner::new(&made).expect("a tool");
    let told = planner.choice(&question(&[])).expect("a choice");
    assert_eq!(told["search_templates"], quote(CHOICE));
    assert_eq!(told["system_prompt"], include_str!("choose_system.txt"));
    assert_eq!(told["user_prompt"], include_str!("choose_user.txt"));
    let own = [
        ("template_selection_system_prompt", "s"),
        ("template_selection_user_prompt", "u"),
    ];
    let told = planner.choice(&question(&own)).expect("a choice");
    assert_eq!(
        (told["system_prompt"].as_str(), told["user_prompt"].as_str()),
        ("s", "u")
    );
    let told = planner.asked(question(&[]), Some("a \"b\""), (&json!({}), None), "noon");
    assert_eq!(told["template"], r#""a \"b\"""#);

    let written = Planner::new(&params(&[("generation_type", "llmGenerated")])).expect("a tool");
    assert_eq!(written.choice(&question(&[])), None);
}

#[rstest]
#[case::plain(r#"{"query": {"a": 1}}"#, r#"{"query":{"a":1}}"#)]
#[case::among_words("So:\n```json\n{\"size\": 2}\n```", r#"{"size":2}"#)]
#[case::no_query("I cannot", ALL)]
#[case::cut_off(r#"{"query": "#, ALL)]
#[case::nothing(" ", r#"{"about":"what leaks"}"#)]
#[case::null("null", r#"{"about":"what leaks"}"#)]
fn the_query_is_found_in_an_answer(#[case] answer: &str, #[case] query: &str) {
    let made = params(&[("fallback_query", r#"{"about":"${parameters.question}"}"#)]);
    let planner = Planner::new(&made).expect("a tool");
    let asked = params(&[("question", "what leaks")]);
    assert_eq!(planner.query(answer, &asked).as_deref(), Ok(query));
}
