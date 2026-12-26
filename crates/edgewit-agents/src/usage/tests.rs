use rstest::rstest;

use super::*;

fn answer(value: Value) -> Map<String, Value> {
    serde_json::from_value(value).unwrap()
}

fn usage() -> Usage {
    Usage::of(Model {
        id: "m".to_owned(),
        name: "n".to_owned(),
        url: "u".to_owned(),
    })
}

#[rstest]
#[case::openai(
    Interface::OpenAi,
    json!({"usage": {"prompt_tokens": 1, "completion_tokens": 2, "total_tokens": 3,
        "prompt_tokens_details": {"cached_tokens": 4}, "completion_tokens_details": {"reasoning_tokens": 5}}}),
    json!({"input_tokens": 1, "output_tokens": 2, "total_tokens": 3, "cache_read_input_tokens": 4, "reasoning_tokens": 5})
)]
#[case::claude(
    Interface::Claude,
    json!({"usage": {"inputTokens": 1, "outputTokens": 2, "totalTokens": 3, "cacheReadInputTokens": 4, "cacheWriteInputTokens": 5}}),
    json!({"input_tokens": 1, "output_tokens": 2, "total_tokens": 3, "cache_read_input_tokens": 4, "cache_creation_input_tokens": 5})
)]
#[case::gemini(
    Interface::Gemini,
    json!({"usageMetadata": {"promptTokenCount": 1, "candidatesTokenCount": 2, "totalTokenCount": 3,
        "cachedContentInputTokenCount": 4, "thoughtsTokenCount": 5}}),
    json!({"input_tokens": 1, "output_tokens": 2, "total_tokens": 3, "cache_read_input_tokens": 4, "reasoning_tokens": 5})
)]
fn tokens_are_counted(
    #[case] interface: Interface,
    #[case] said: Value,
    #[case] mut counts: Value,
) {
    let mut usage = usage();
    usage.add(Some(interface), &answer(said));
    let shown = usage.show().unwrap();
    for (name, value) in [("model_id", "m"), ("model_name", "n"), ("model_url", "u")] {
        counts[name] = value.into();
    }
    counts["turn"] = 1.into();
    assert_eq!(shown["name"], "token_usage");
    assert_eq!(shown["dataAsMap"]["per_turn_usage"], json!([counts]));
}

#[test]
fn the_tokens_of_all_turns_are_added_up() {
    let mut usage = usage();
    for count in [1, 2] {
        let said = answer(json!({"usage": {"total_tokens": count}}));
        usage.add(Some(Interface::OpenAi), &said);
    }
    let shown = usage.show().unwrap();
    let model = &shown["dataAsMap"]["per_model_usage"][0];
    assert_eq!(
        (&model["total_tokens"], &model["call_count"]),
        (&json!(3), &json!(2))
    );
    assert_eq!(shown["dataAsMap"]["per_turn_usage"][1]["turn"], 2);
}

#[rstest]
#[case::no_interface(None, json!({"usage": {"total_tokens": 1}}))]
#[case::nothing_said(Some(Interface::OpenAi), json!({}))]
fn nothing_is_shown_without_counts(#[case] interface: Option<Interface>, #[case] said: Value) {
    let mut usage = usage();
    usage.add(interface, &answer(said));
    assert_eq!(usage.show(), None);
}

#[test]
fn the_tokens_of_another_agent_are_added() {
    let said = |count: u64| answer(json!({"usage": {"total_tokens": count}}));
    let mut other = Usage::of(Model {
        id: "o".to_owned(),
        ..Model::default()
    });
    other.add(Some(Interface::OpenAi), &said(5));
    other.add(Some(Interface::OpenAi), &said(6));
    let mut usage = usage();
    usage.add(Some(Interface::OpenAi), &said(1));
    usage.merge(&other.show().unwrap());
    usage.merge(&json!({"name": "response"}));
    let shown = usage.show().unwrap()["dataAsMap"].take();
    let turns = shown["per_turn_usage"].as_array().unwrap();
    let turns: Vec<_> = turns
        .iter()
        .map(|turn| (&turn["turn"], &turn["model_id"], &turn["total_tokens"]))
        .collect();
    let wanted = [
        (json!(1), json!("m"), json!(1)),
        (json!(2), json!("o"), json!(5)),
        (json!(3), json!("o"), json!(6)),
    ];
    assert_eq!(
        turns,
        wanted.each_ref().map(|(at, id, count)| (at, id, count))
    );
    let models = json!([
        {"model_id": "m", "model_name": "n", "model_url": "u", "total_tokens": 1, "call_count": 1},
        {"model_id": "o", "model_name": "", "model_url": "", "total_tokens": 11, "call_count": 2},
    ]);
    assert_eq!(shown["per_model_usage"], models);
}
