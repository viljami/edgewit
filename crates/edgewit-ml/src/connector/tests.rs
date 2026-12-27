use rstest::rstest;

use super::*;

fn connector(changes: &Value) -> Value {
    let mut connector = json!({
        "name": "c",
        "version": 1,
        "protocol": "http",
        "parameters": {"model": "m1", "a": [1, 2], "b": {"c": 1}, "d": true, "n": null},
        "credential": {"openAI_key": "test-token"},
        "actions": [{"action_type": "PREDICT", "method": "POST", "url": "https://${parameters.host}/${parameters.model}"}],
    });
    for (name, value) in changes.as_object().unwrap() {
        connector[name] = value.clone();
    }
    connector
}

fn read(changes: &Value) -> Result<Connector, Refusal> {
    Connector::read(&connector(changes))
}

#[test]
fn a_connector_is_shown_without_its_credential() {
    let config = json!({"max_connection": 5});
    let connector = read(&json!({"description": "d", "client_config": config})).unwrap();
    let shown = connector.show();
    let expected = json!({
        "name": "c",
        "version": "1",
        "description": "d",
        "protocol": "http",
        "parameters": {"model": "m1", "a": "[1,2]", "b": "{\"c\":1}", "d": "true", "n": "null"},
        "actions": [
            {"action_type": "PREDICT", "method": "POST", "url": "https://${parameters.host}/${parameters.model}"}
        ],
        "client_config": ClientConfig {max_connection: 5, ..ClientConfig::default()},
    });
    assert_eq!(shown, expected);
    let written = format!("{connector:?}");
    assert!(
        written.contains("PREDICT") && !written.contains("test-token"),
        "{written}"
    );
}

#[rstest]
#[case::name(json!({"name": null, "version": null}), "Connector name is null")]
#[case::version(json!({"version": null, "protocol": null}), "Connector version is null")]
#[case::protocol(json!({"protocol": null, "credential": null}), "Connector protocol is null")]
#[case::credential(json!({"credential": null, "protocol": "ftp"}), "Connector credential is null or empty list")]
#[case::empty_credential(json!({"credential": {}}), "Connector credential is null or empty list")]
#[case::unknown_protocol(
    json!({"protocol": "ftp", "actions": []}),
    "Unsupported connector protocol. Please use one of [aws_sigv4, http, google_cloud, mcp_sse, mcp_streamable_http]"
)]
#[case::other_protocol(
    json!({"protocol": "google_cloud"}), "The connector protocol [google_cloud] is not supported by Edgewit"
)]
#[case::no_actions(json!({"actions": null}), "No actions configured for this connector")]
#[case::action(json!({"actions": [{}]}), "action type can't be null")]
#[case::keys(json!({"protocol": "aws_sigv4"}), "Missing credential")]
#[case::secret(json!({"protocol": "aws_sigv4", "credential": {"access_key": "a"}}), "Missing credential")]
#[case::service(
    json!({"protocol": "aws_sigv4", "credential": {"access_key": "a", "secret_key": "changeme"}}), "Missing service name"
)]
#[case::region(
    json!({"protocol": "aws_sigv4", "credential": {"access_key": "a", "secret_key": "changeme"},
        "parameters": {"service_name": "bedrock"}}),
    "Missing region"
)]
#[case::batches(json!({"batch_job_status": {}}), "[batch_job_status] is not supported by Edgewit")]
fn a_connector_that_cannot_be_used_is_refused(#[case] changes: Value, #[case] reason: &str) {
    assert_eq!(read(&changes), Err(Refusal::bad(reason)));
}

#[test]
fn a_connector_for_aws_says_how_to_sign() {
    let connector = read(&json!({
        "protocol": "aws_sigv4",
        "credential": {"access_key": "a", "secret_key": "changeme", "session_token": "test-token", "region": "eu"},
        "parameters": {"service_name": "bedrock"},
    }))
    .unwrap();
    let aws = Aws {
        access_key: "a".to_owned(),
        secret_key: "changeme".to_owned(),
        session_token: Some("test-token".to_owned()),
        service: "bedrock".to_owned(),
        region: "eu".to_owned(),
    };
    assert_eq!(connector.aws(), Ok(Some(aws.clone())));
    let written = format!("{aws:?}");
    assert!(written.contains("bedrock"), "{written}");
    assert!(!written.contains("changeme") && !written.contains("test-token"));
    assert_eq!(read(&json!({})).unwrap().aws(), Ok(None));
}

#[test]
fn an_update_adds_parameters_and_replaces_the_rest() {
    let mut connector = read(&json!({"parameters": {"a": 1, "b": 2}, "description": "d"})).unwrap();
    connector
        .update(&json!({"name": "z", "parameters": {"b": 3, "c": 4}}))
        .unwrap();
    let shown = connector.show();
    assert_eq!(
        (&shown["name"], &shown["description"], &shown["version"]),
        (&json!("z"), &json!("d"), &json!("1"))
    );
    assert_eq!(shown["parameters"], json!({"a": "1", "b": "3", "c": "4"}));
    assert_eq!(connector.credential["openAI_key"], "test-token");

    connector
        .update(&json!({
            "version": 2,
            "description": "e",
            "credential": {"x": "changeme"},
            "client_config": {"read_timeout": 1},
            "actions": [{"action_type": "execute", "method": "GET", "url": "https://x/"}],
        }))
        .unwrap();
    let shown = connector.show();
    assert_eq!(
        (
            &shown["version"],
            &shown["description"],
            &shown["actions"][0]["url"],
            &shown["client_config"]["read_timeout"]
        ),
        (&json!("2"), &json!("e"), &json!("https://x/"), &json!(1))
    );
    assert_eq!(
        connector.credential,
        Texts::from([("x".to_owned(), "changeme".to_owned())])
    );
    let refusal = connector.update(&json!({"protocol": "zork"})).unwrap_err();
    assert!(refusal.reason.starts_with("Unsupported connector protocol"));
}

#[test]
fn the_urls_have_the_parameters_that_are_known() {
    let connector = read(&json!({})).unwrap();
    assert_eq!(
        connector.urls(),
        Ok(vec!["https://${parameters.host}/m1".to_owned()])
    );
}

#[test]
fn a_connector_needs_an_action_to_predict() {
    let actions = json!([{"action_type": "execute", "method": "GET", "url": "https://x/"}]);
    let connector = read(&json!({"actions": actions})).unwrap();
    let reason = "no PREDICT action found";
    assert_eq!(connector.predict(), Err(Refusal::bad(reason)));
}

#[test]
fn a_tool_uses_the_action_to_execute() {
    let action = json!({"action_type": "execute", "method": "GET", "url": "https://x/", "request_body": "b"});
    let predict = json!({"action_type": "predict", "method": "POST", "url": "https://y/"});
    let connector = read(&json!({"actions": [predict, action]})).unwrap();
    let tool = connector.for_tool().unwrap();
    assert_eq!(tool.predict().unwrap().url, "https://x/");
    let refusal = read(&json!({})).unwrap().for_tool().unwrap_err();
    assert_eq!(refusal, Refusal::bad("no EXECUTE action found"));
}
