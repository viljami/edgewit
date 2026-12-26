use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::{Value, json};

use super::{Hit, Prompt, Scale, TEMPLATE, cut, limit, template, tokens};
use crate::queries::Entry;

fn prompt(template: &str, limit: u64) -> Prompt {
    Prompt {
        scale: Scale::Score,
        template: template.into(),
        limit,
    }
}

fn hits(sources: &[&str]) -> Vec<Hit> {
    let hits = sources.iter().enumerate().map(|(at, source)| Hit {
        id: format!("shop::{at}"),
        source: (*source).to_owned(),
    });
    hits.collect()
}

fn entry(custom: &[(&str, &str)]) -> Entry {
    let custom = custom
        .iter()
        .map(|(name, value)| ((*name).into(), (*value).into()));
    Entry {
        text: "red \"shoe\"".into(),
        custom: custom.collect::<BTreeMap<_, _>>(),
    }
}

/// What the user says in a call, out of its messages.
fn user(call: &Value) -> String {
    let messages = call["messages"].as_str().expect("messages");
    let messages: Value = serde_json::from_str(messages).expect("messages are JSON");
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[1]["role"], "user");
    messages[1]["content"].as_str().expect("a text").to_owned()
}

#[test]
fn a_call_has_the_query_and_the_documents_in_every_form_that_connectors_take() {
    let calls = prompt(TEMPLATE, 4000).calls(&entry(&[]), &hits(&["{\"a\":1}"]));
    let [call] = calls.as_slice() else {
        panic!("one call: {calls:?}");
    };
    let expected = r#"SearchText: red "shoe"; Hits: [{"id":"shop::0","source":"{\"a\":1}"}]"#;
    assert_eq!(user(call), expected);
    let inner = call["user_prompt"].as_str().expect("a text");
    let inner: Value = serde_json::from_str(&format!("\"{inner}\"")).expect("a JSON text");
    assert_eq!(inner, expected);
    let schema = call["response_format"].as_str().expect("a schema");
    let schema: Value = serde_json::from_str(schema).expect("JSON");
    let ratings = "/json_schema/schema/properties/ratings/items/properties/rating_score";
    assert_eq!(schema.pointer(ratings), Some(&json!({"type": "number"})));
}

#[rstest]
#[case::score(Scale::Score, "from 0.0 to 1.0")]
#[case::binary(Scale::Binary, "RELEVANT or IRRELEVANT")]
fn the_model_is_told_how_to_rate(#[case] scale: Scale, #[case] told: &str) {
    let prompt = Prompt {
        scale,
        ..prompt(TEMPLATE, 4000)
    };
    let call = &prompt.calls(&entry(&[]), &hits(&["a"]))[0];
    let system = call["system_prompt"].as_str().expect("a text");
    assert!(system.contains(told), "{system}");
    assert_eq!(Scale::named(scale.name()), Some(scale));
}

#[rstest]
#[case::both_names("{{queryText}}|{{ searchText }}", "red \"shoe\"|red \"shoe\"")]
#[case::reference("{{reference}}|{{referenceAnswer}}", "a boot|a boot")]
#[case::another_field("{{brand}}", "Hald")]
#[case::unknown("a{{nope}}b", "ab")]
#[case::not_closed("a {{brand", "a {{brand")]
#[case::hits(
    "{{results}}{{hits}}",
    r#"[{"id":"shop::0","source":"x"}][{"id":"shop::0","source":"x"}]"#
)]
fn a_template_is_filled(#[case] template: &str, #[case] expected: &str) {
    let entry = entry(&[("referenceAnswer", "a boot"), ("brand", "Hald")]);
    let calls = prompt(template, 4000).calls(&entry, &hits(&["x"]));
    assert_eq!(user(&calls[0]), expected);
}

#[test]
fn text_of_a_query_is_no_template() {
    let mut entry = entry(&[("brand", "Hald")]);
    entry.text = "{{brand}}".into();
    let calls = prompt("{{queryText}}", 4000).calls(&entry, &hits(&["x"]));
    assert_eq!(user(&calls[0]), "{{brand}}");
}

#[test]
fn many_documents_need_many_calls() {
    let long = "word ".repeat(300);
    let all = hits(&[long.as_str(); 7]);
    let prompt = prompt(TEMPLATE, 1500);
    let calls = prompt.calls(&entry(&[]), &all);
    let counts: Vec<usize> = calls
        .iter()
        .map(|call| user(call).matches("shop::").count())
        .collect();
    assert_eq!(counts.iter().sum::<usize>(), 7);
    assert!(calls.len() > 1, "{counts:?}");
    assert!(counts[0] > 1, "{counts:?}");
    for call in &calls {
        let used = tokens(&prompt.scale.instructions()) + tokens(&user(call));
        assert!(used <= prompt.limit, "{used}");
    }
    assert_eq!(prompt.calls(&entry(&[]), &[]), Vec::<Value>::new());
}

#[test]
fn a_call_is_as_long_as_it_may_be() {
    let instructions = "Look at the text. ".repeat(80);
    let prompt = prompt(&format!("{instructions}{TEMPLATE}"), 1500);
    let calls = prompt.calls(&entry(&[]), &hits(&["word"; 200]));
    let used: Vec<u64> = calls
        .iter()
        .map(|call| tokens(&prompt.scale.instructions()) + tokens(&user(call)))
        .collect();
    let (_, full) = used.split_last().expect("calls");
    assert!(full.len() > 1, "{used:?}");
    // The parts of a call are rounded up, each by less than a token.
    assert!(
        full.iter().all(|used| (1300..=1500).contains(used)),
        "{used:?}"
    );
}

#[test]
fn a_document_that_is_too_long_is_cut() {
    let long = "word ".repeat(5000);
    let prompt = prompt(TEMPLATE, 1000);
    let calls = prompt.calls(&entry(&[]), &hits(&["short", &long, "end"]));
    let users: Vec<String> = calls.iter().map(user).collect();
    let words: usize = users.iter().map(|user| user.matches("word").count()).sum();
    assert!((100..5000).contains(&words), "{words}");
    for (at, user) in users.iter().enumerate() {
        assert!(tokens(user) <= 1000, "{at}");
    }
    assert!(users[0].contains("short"));
    assert!(users[users.len() - 1].contains("end"));
}

#[rstest]
#[case::words("four words are here", 5)]
#[case::signs("{}[]", 2)]
#[case::another_script("水泵", 2)]
#[case::nothing("", 0)]
fn tokens_are_about(#[case] text: &str, #[case] expected: u64) {
    assert_eq!(tokens(text), expected);
}

#[rstest]
#[case::fits("abcdefgh", 2, "abcdefgh")]
#[case::too_long("abcdefghi", 2, "abcdefgh")]
#[case::quotes("\"a\"b\"", 2, "\"a")]
#[case::between_characters("水泵水", 2, "水泵")]
fn a_text_is_cut_after_tokens(#[case] text: &str, #[case] most: u64, #[case] expected: &str) {
    let mut text = text.to_owned();
    cut(&mut text, most);
    assert_eq!(text, expected);
}

#[rstest]
#[case::none(None, TEMPLATE)]
#[case::blank(Some(" "), TEMPLATE)]
#[case::own(Some("{{hits}} {{queryText}}"), "{{hits}} {{queryText}}")]
#[case::other_names(Some("{{results}} {{searchText}}"), "{{results}} {{searchText}}")]
fn a_template_that_can_be_used(#[case] given: Option<&str>, #[case] expected: &str) {
    assert_eq!(template(given), Ok(expected.to_owned()));
}

#[rstest]
#[case::no_hits(
    "{{queryText}}",
    "{{hits}} or {{results}} placeholder to provide documents for rating"
)]
#[case::no_text(
    "{{hits}}",
    "{{queryText}} or {{searchText}} placeholder to provide the search query"
)]
fn a_template_without_what_it_needs(#[case] given: &str, #[case] why: &str) {
    let expected = format!(
        "Prompt template must include either {why}. Example: 'Query: {{{{queryText}}}}\\n\\nDocuments: {{{{hits}}}}'"
    );
    assert_eq!(template(Some(given)), Err(expected));
}

#[rstest]
#[case::longest(0, true)]
#[case::too_long(1, false)]
fn a_long_template(#[case] more: usize, #[case] fits: bool) {
    let start = "{{hits}}{{queryText}}";
    let given = format!("{start}{}", "a".repeat(10_000 - start.len() + more));
    assert_eq!(template(Some(&given)).is_ok(), fits);
}

#[rstest]
#[case::none(json!(null), Ok(4000))]
#[case::least(json!(1000), Ok(1000))]
#[case::most(json!("500000"), Ok(500_000))]
#[case::too_few(json!(999), Err("TokenLimit must be between 1000 and 500000, got: 999"))]
#[case::too_many(json!(500_001), Err("TokenLimit must be between 1000 and 500000, got: 500001"))]
#[case::below_zero(json!(-1), Err("TokenLimit must be between 1000 and 500000, got: -1"))]
#[case::no_number(json!("many"), Err("Invalid tokenLimit value. Expected numeric value, got: \"many\""))]
fn the_limit_of_tokens(#[case] given: Value, #[case] expected: Result<u64, &str>) {
    assert_eq!(limit(&given), expected.map_err(str::to_owned));
}
