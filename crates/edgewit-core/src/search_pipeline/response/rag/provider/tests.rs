//! What the servers are asked, and what they answer, as OpenSearch 3.10.1 has it.

use rstest::rstest;

use super::*;

const OPENAI: Provider<'_> = Provider::OpenAi("gpt");

#[rstest]
#[case::another("gpt", None, OPENAI)]
#[case::a_name_with_a_slash("a/gpt", None, Provider::OpenAi("a/gpt"))]
#[case::bedrock("bedrock/claude", None, Provider::Text("completion"))]
#[case::cohere("cohere/command", None, Provider::Text("text"))]
#[case::converse("bedrock-converse/claude", None, Provider::Converse)]
#[case::a_field("bedrock-converse/claude", Some("mine"), Provider::Text("mine"))]
fn the_name_of_the_model_says_whose_it_is(
    #[case] name: &str,
    #[case] field: Option<&str>,
    #[case] expected: Provider,
) {
    assert_eq!(Provider::of(name, field), expected);
}

#[rstest]
#[case::openai(OPENAI, json!({
    "model": "gpt",
    "messages": r#"[{"content":[{"text":"s","type":"text"}],"role":"system"},{"content":[{"text":"QUESTION: q\n","type":"text"},{"text":"ANSWER:","type":"text"}],"role":"user"}]"#,
}))]
#[case::converse(Provider::Converse, json!({
    "system_prompt": "s",
    "messages": r#"[{"content":[{"text":"u"},{"text":"QUESTION: q\n"},{"text":"ANSWER:"}],"role":"user"}]"#,
}))]
#[case::text(Provider::Text("x"), json!({"inputs": "s\nQUESTION: q\n"}))]
fn each_gets_parameters_of_its_own(#[case] provider: Provider, #[case] expected: Value) {
    let is_converse = provider == Provider::Converse;
    let prompt = Prompt {
        system: Some("s".to_owned()),
        instructions: is_converse.then(|| "u".to_owned()),
        contexts: &[],
        history: &[],
        question: Some("q"),
        blocks: &[],
    };
    assert_eq!(Value::Object(provider.parameters(prompt)), expected);
}

/// The answer of `_predict` with what the server says.
fn predicted(said: &Value) -> Value {
    json!({"inference_results": [{"output": [{"name": "response", "dataAsMap": said}], "status_code": 200}]})
}

#[rstest]
#[case::openai(OPENAI, json!({"choices": [{"message": {"content": "yes"}}]}), Ok("yes"))]
#[case::openai_error(OPENAI, json!({"error": {"message": "no"}}), Err("no"))]
#[case::converse(Provider::Converse, json!({"output": {"message": {"content": [{"text": "yes"}]}}}), Ok("yes"))]
#[case::converse_error(Provider::Converse, json!({"output": {"error": {"message": "no"}}}), Err("no"))]
#[case::text(Provider::Text("a"), json!({"a": "yes"}), Ok("yes"))]
#[case::text_error(Provider::Text("a"), json!({"error": {"message": "no"}}), Err("no"))]
#[case::text_nowhere(Provider::Text("a"), json!({"b": "yes"}), Err("Unknown error or response."))]
fn an_answer_or_an_error(
    #[case] provider: Provider,
    #[case] said: Value,
    #[case] expected: Result<&str, &str>,
) {
    let expected = expected.map(str::to_owned).map_err(str::to_owned);
    assert_eq!(provider.read(&predicted(&said)), Ok(expected));
}

/// OpenSearch answers with exceptions of Java.
#[rstest]
#[case::no_choice(OPENAI, predicted(&json!({"choices": []})), r#"[openai] models have it: {"choices":[]}"#)]
#[case::no_content(OPENAI, predicted(&json!({"choices": [{"message": {"content": null}}]})), r#"[openai] models have it: {"choices":[{"message":{"content":null}}]}"#)]
#[case::converse(Provider::Converse, predicted(&json!({"x": 1})), r#"[bedrock-converse] models have it: {"x":1}"#)]
#[case::vectors(OPENAI, json!({"inference_results": [{"output": [{"data": [1]}]}]}), "[openai] models have it: {}")]
fn an_answer_of_another_kind(#[case] provider: Provider, #[case] said: Value, #[case] ends: &str) {
    let refused = provider.read(&said).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::IllegalStateException);
    let start = "the model's answer has no text where ";
    assert_eq!(refused.reason, format!("{start}{ends}"));
}
