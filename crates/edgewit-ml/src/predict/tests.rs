use rstest::rstest;
use serde_json::json;

use super::*;
use crate::tensor;

fn connector(parameters: &Value, action: &Value) -> Connector {
    let mut whole = json!({
        "action_type": "predict",
        "method": "post",
        "url": "https://models.example/${parameters.model}",
        "headers": {"Authorization": "Bearer ${credential.key}", "X-User": "${parameters.user}"},
        "request_body": r#"{"input": ${parameters.input}, "model": "${parameters.model}"}"#,
    });
    for (name, value) in action.as_object().unwrap() {
        whole[name] = value.clone();
    }
    let mut all = json!({"model": "m1", "user": "u"});
    for (name, value) in parameters.as_object().unwrap() {
        all[name] = value.clone();
    }
    let body = json!({"name": "c", "version": 1, "protocol": "http", "credential": {"key": "test-token"},
        "parameters": all, "actions": [whole]});
    Connector::read(&body).unwrap()
}

fn call(parameters: &Value) -> Input {
    input("remote", &json!({"parameters": parameters})).unwrap()
}

fn docs(docs: &Value) -> Input {
    input("text_embedding", &json!({"text_docs": docs})).unwrap()
}

#[test]
fn a_request_has_the_parameters_and_the_credential() {
    let plan = plan(
        &connector(&json!({}), &json!({})),
        &call(&json!({"input": ["a \"b\""], "model": "m2"})),
    )
    .unwrap();
    let headers = [("Authorization", "Bearer test-token"), ("X-User", "u")];
    let request = Request {
        method: "POST".to_owned(),
        url: "https://models.example/m2".to_owned(),
        headers: headers
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .to_vec(),
        body: r#"{"input": ["a \"b\""], "model": "m2"}"#.to_owned(),
    };
    let written = format!("{request:?}");
    assert!(written.contains("https://models.example/m2") && !written.contains("test-token"));
    assert_eq!(plan.requests, [request]);
}

#[test]
fn a_call_cannot_ask_for_the_credential() {
    let action = json!({"headers": {"X-Note": "${parameters.note}"}});
    let connector = connector(&json!({}), &action);
    let plan = plan(
        &connector,
        &call(&json!({"input": [], "note": "${credential.key}"})),
    )
    .unwrap();
    assert_eq!(plan.requests[0].headers[0].1, "${credential.key}");
}

/// A list as in OpenSearch; that escapes text twice.
#[rstest]
#[case::list(json!(["a \"b\"", 1]), r#"["a \"b\"",1]"#)]
#[case::text(json!("a \"b\""), r#"a "b""#)]
fn a_parameter_can_hold_a_value_as_text(#[case] value: Value, #[case] expected: &str) {
    let action = json!({"request_body": r#"{"prompt": "${parameters.prompt}"}"#});
    let prompt = json!({"prompt": "Sum up: ${parameters.notes.toString()}"});
    let plan = plan(
        &connector(&prompt, &action),
        &call(&json!({"notes": value})),
    );
    let sent: Value = serde_json::from_str(&plan.unwrap().requests[0].body).unwrap();
    let expected = format!("Sum up: {expected}");
    assert_eq!(sent["prompt"], expected);
}

#[test]
fn texts_are_escaped_unless_the_call_says_otherwise() {
    let action = json!({"request_body": r#"{"a": "${parameters.a}", "b": ${parameters.b}}"#});
    let connector = connector(&json!({}), &action);
    let parameters = json!({"a": "x\ny", "b": "\"raw\"", "no_escape_params": "z, b"});
    let plan = plan(&connector, &call(&parameters)).unwrap();
    assert_eq!(plan.requests[0].body, r#"{"a": "x\ny", "b": "raw"}"#);
}

#[rstest]
#[case::together(json!({}), json!({}), &["[\"a\",\"b\",\"c\"]"])]
#[case::in_steps(json!({"input_docs_processed_step_size": 2}), json!({}), &["[\"a\",\"b\"]", "[\"c\"]"])]
#[case::one_by_one(
    json!({}),
    json!({"pre_process_function": "connector.pre_process.bedrock.embedding",
        "request_body": "[\"${parameters.inputText}\"]"}),
    &["[\"a\"]", "[\"b\"]", "[\"c\"]"]
)]
fn texts_are_sent_in_parts(
    #[case] parameters: Value,
    #[case] action: Value,
    #[case] bodies: &[&str],
) {
    let mut whole = json!({"request_body": "${parameters.input}"});
    whole
        .as_object_mut()
        .unwrap()
        .extend(action.as_object().unwrap().clone());
    let plan = plan(
        &connector(&parameters, &whole),
        &docs(&json!(["a", "b", "c"])),
    )
    .unwrap();
    let sent: Vec<&str> = plan
        .requests
        .iter()
        .map(|request| request.body.as_str())
        .collect();
    assert_eq!(sent, bodies);
}

#[rstest]
#[case::missing(json!({}), json!({}), json!({}), "Invalid payload: {\"input\": ${parameters.input}, \"model\": \"m1\"}")]
#[case::header(
    json!({}), json!({"headers": {"X": "${parameters.nope}"}}), json!({"input": []}),
    "Header 'X' contains unresolved placeholder. Required parameter is missing."
)]
#[case::no_body(json!({}), json!({"request_body": null}), json!({}), "Content length is 0. Aborting request to remote model")]
#[case::processors(
    json!({}), json!({}), json!({"input": [], "output_processors": []}), "[output_processors] is not supported by Edgewit"
)]
fn a_call_that_cannot_be_made_is_refused(
    #[case] parameters: Value,
    #[case] action: Value,
    #[case] brought: Value,
    #[case] reason: &str,
) {
    let refused = plan(&connector(&parameters, &action), &call(&brought)).unwrap_err();
    assert_eq!(refused, Refusal::bad(reason));
}

#[rstest]
#[case::zero("0")]
#[case::text("x")]
fn a_step_is_a_positive_number(#[case] step: &str) {
    let connector = connector(&json!({"input_docs_processed_step_size": step}), &json!({}));
    let reason = "Invalid parameter: input_docs_processed_step_size. It must be positive integer.";
    let refused = plan(&connector, &docs(&json!(["a"]))).unwrap_err();
    assert_eq!(refused, Refusal::bad(reason));
}

#[test]
fn a_request_without_a_template_sends_the_body_of_the_call() {
    let connector = connector(&json!({}), &json!({"request_body": null}));
    let plan = plan(&connector, &call(&json!({"http_body": {"a": 1}}))).unwrap();
    assert_eq!(plan.requests[0].body, r#"{"a":1}"#);
}

#[test]
fn a_query_needs_a_function() {
    let input = input(
        "text_similarity",
        &json!({"query_text": "q", "text_docs": ["a"]}),
    )
    .unwrap();
    let refused = plan(&connector(&json!({}), &json!({})), &input).unwrap_err();
    assert_eq!(
        refused,
        Refusal::bad("pre_process_function not defined in connector")
    );
}

#[rstest]
#[case::no_docs("text_embedding", json!({}), 400, "Empty text docs")]
#[case::no_docs_to_compare("text_similarity", json!({"query_text": "q"}), 400, "No text documents were provided")]
#[case::no_query("text_similarity", json!({"text_docs": ["a"]}), 400, "No query text was provided")]
#[case::unknown("zork", json!({}), 404, "Wrong function name")]
#[case::docs_as_text("sparse_encoding", json!({"text_docs": "a"}), 400, "[text_docs] must be a list")]
#[case::other_action("remote", json!({"action_type": "batch_predict"}), 400, "[action_type] batch_predict is not supported by Edgewit")]
fn input_that_cannot_be_used_is_refused(
    #[case] algorithm: &str,
    #[case] body: Value,
    #[case] status: u16,
    #[case] reason: &str,
) {
    let refused = Refusal {
        status,
        ..Refusal::bad(reason)
    };
    assert_eq!(input(algorithm, &body), Err(refused));
}

fn answered(action: &Value, brought: &Value, status: u16, body: &str) -> Result<Value, Refusal> {
    let parameters = json!({"input": []});
    let plan = plan(&connector(&parameters, action), &call(brought))?;
    let output = plan.read(status, body.as_bytes())?;
    Ok(tensor::answer(&[output])["inference_results"][0].clone())
}

#[rstest]
#[case::whole(json!({}), json!({"dataAsMap": {"a": {"b": "c"}}, "name": "response"}))]
#[case::part(json!({"response_filter": "$.a"}), json!({"dataAsMap": {"b": "c"}, "name": "response"}))]
#[case::text(json!({"response_filter": "$.a.b"}), json!({"dataAsMap": {"response": "c"}, "name": "response"}))]
#[case::path_to_nothing(json!({"response_filter": "$.x"}), json!({"dataAsMap": {"a": {"b": "c"}}, "name": "response"}))]
fn an_answer_is_shown_as_the_filter_says(#[case] brought: Value, #[case] tensor: Value) {
    let found = answered(&json!({}), &brought, 200, r#"{"a": {"b": "c"}}"#);
    assert_eq!(found, Ok(json!({"output": [tensor], "status_code": 200})));
}

#[test]
fn an_answer_goes_through_the_function() {
    let action = json!({"post_process_function": "connector.post_process.openai.embedding"});
    let found = answered(
        &action,
        &json!({}),
        201,
        r#"{"data": [{"embedding": [1]}]}"#,
    )
    .unwrap();
    assert_eq!(found["output"][0]["data"], json!([1]));
    assert_eq!(found["status_code"], 201);
}

#[rstest]
#[case::refused(
    401,
    "no key",
    Refusal::status(401, "Error from remote service: no key")
)]
#[case::moved(301, "x", Refusal::status(301, "Error from remote service: x"))]
#[case::refused_in_silence(
    500,
    " ",
    Refusal::status(500, "Remote service returned error status 500 with empty body")
)]
#[case::silence(
    200,
    "",
    Refusal::status(502, "Remote service returned empty response body")
)]
#[case::no_json(
    200,
    "plain",
    Refusal::bad("Invalid JSON format: expected value at line 1 column 1")
)]
fn an_answer_that_cannot_be_read_is_refused(
    #[case] status: u16,
    #[case] body: &str,
    #[case] refusal: Refusal,
) {
    assert_eq!(answered(&json!({}), &json!({}), status, body), Err(refusal));
}
