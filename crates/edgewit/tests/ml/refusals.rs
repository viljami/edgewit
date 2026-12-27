//! What `_plugins/_ml` refuses.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    CONNECTORS, MODELS,
    setup::{App, app, reason},
};

#[rstest]
#[case::connector(
    "POST",
    "connectors/_create",
    500,
    "i_o_exception",
    "Create Connector request has empty body"
)]
#[case::connector_change(
    "PUT",
    "connectors/c",
    400,
    "parse_exception",
    "Failed to update connector: Request body is empty"
)]
#[case::model(
    "POST",
    "models/_register",
    400,
    "parse_exception",
    "request body is required"
)]
#[case::model_change(
    "PUT",
    "models/m",
    400,
    "parse_exception",
    "Update model request has empty body"
)]
#[case::call(
    "POST",
    "models/m/_predict",
    400,
    "parse_exception",
    "request body is required"
)]
#[case::group(
    "POST",
    "model_groups/_register",
    400,
    "parse_exception",
    "Model group request has empty body"
)]
#[case::group_change(
    "PUT",
    "model_groups/g",
    400,
    "parse_exception",
    "Model group request has empty body"
)]
#[case::search(
    "GET",
    "models/_search",
    400,
    "parse_exception",
    "request body or source parameter is required"
)]
#[case::no_connector(
    "GET",
    "connectors/gone",
    404,
    "status_exception",
    "Failed to find connector with the provided connector id: gone"
)]
#[case::no_model(
    "GET",
    "models/gone",
    404,
    "status_exception",
    "Failed to find model with the provided model id: gone"
)]
#[case::no_model_to_deploy(
    "POST",
    "models/gone/_deploy",
    404,
    "status_exception",
    "Failed to find model"
)]
#[case::no_model_to_undeploy(
    "POST",
    "models/gone/_undeploy",
    404,
    "status_exception",
    "Failed to find model"
)]
#[case::no_model_to_call(
    "POST",
    "models/gone/_predict",
    404,
    "status_exception",
    "Failed to find model"
)]
#[case::no_task("GET", "tasks/gone", 404, "status_exception", "Failed to find task")]
#[tokio::test]
async fn a_request_without_a_body_or_a_target_is_refused(
    #[future(awt)] app: App,
    #[case] method: &str,
    #[case] path: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] why: &str,
) {
    app.model().await;
    let request = format!("{method} /_plugins/_ml/{path}");
    let (answered, answer) = app.call(&request, None).await;
    assert_eq!(answered, status, "{answer}");
    assert_eq!(
        (answer["error"]["type"].as_str(), reason(&answer)),
        (Some(kind), why)
    );
}

#[rstest]
#[tokio::test]
async fn a_url_that_the_cluster_does_not_trust_is_refused(#[future(awt)] app: App) {
    app.model().await;
    let untrusted = "Connector URL is not matching the trusted connector endpoint regex";
    let mut connector = app.connector();
    connector["actions"][0]["url"] = json!("http://a.example/");
    let actions = connector["actions"].clone();
    let model = json!({"name": "n", "function_name": "remote", "connector": connector.clone()});
    for (request, body) in [
        (format!("POST {CONNECTORS}/_create"), connector),
        (format!("PUT {CONNECTORS}/c"), json!({"actions": actions})),
        (format!("POST {MODELS}/_register"), model),
    ] {
        let (status, answer) = app.call(&request, Some(body)).await;
        assert_eq!((status, reason(&answer)), (400, untrusted), "{request}");
    }
}

#[rstest]
#[tokio::test]
async fn an_unknown_parameter_and_a_broken_body_are_refused(#[future(awt)] app: App) {
    let request = format!("GET {CONNECTORS}/c?zork=1");
    let (status, answer) = app.call(&request, None).await;
    assert_eq!(status, 400);
    assert!(reason(&answer).contains("unrecognized parameter: [zork]"));
    let broken = app
        .server
        .post(&format!("{CONNECTORS}/_create"))
        .text("{\"name\":")
        .await;
    assert_eq!(broken.status_code(), 400);
    let answer: Value = broken.json();
    assert_eq!(answer["error"]["type"], "parse_exception");
}

#[rstest]
#[tokio::test]
async fn the_trusted_urls_are_listed_with_the_defaults(#[future(awt)] app: App) {
    let settings =
        json!({"transient": {"plugins.ml_commons.trusted_connector_endpoints_regex": null}});
    app.done("PUT /_cluster/settings", settings).await;
    let path = "/_cluster/settings?include_defaults=true&flat_settings=true";
    let defaults = app.seen(path).await["defaults"].take();
    let trusted = &defaults["plugins.ml_commons.trusted_connector_endpoints_regex"];
    assert_eq!(trusted.as_array().map(Vec::len), Some(13));
    assert_eq!(trusted[2], "^https://api\\.openai\\.com/.*$");
    assert_eq!(
        defaults["plugins.ml_commons.remote_inference.enabled"],
        "true"
    );
}

#[rstest]
#[tokio::test]
async fn all_together_have_a_limit(#[future(awt)] app: App) {
    let create = format!("POST {CONNECTORS}/_create");
    let sized = |id: &str, bytes: usize| {
        let mut connector = app.connector();
        connector["connector_id"] = json!(id);
        connector["description"] = json!("x".repeat(bytes));
        connector
    };
    app.done(&create, sized("big", 9 << 20)).await;
    let (status, answer) = app.call(&create, Some(sized("more", 2 << 20))).await;
    assert_eq!(status, 400);
    assert!(
        reason(&answer).contains("more than 10485760 bytes"),
        "{answer}"
    );
    let (status, _) = app.call(&format!("GET {CONNECTORS}/more"), None).await;
    assert_eq!(status, 404);
    app.done(&create, sized("small", 1)).await;
}

#[rstest]
#[tokio::test]
async fn a_damaged_file_is_not_replaced(#[future(awt)] app: App) {
    app.model().await;
    let file = app.data.path().join("_ml/ml.json");
    std::fs::write(&file, "words").expect("written");
    for (request, body) in [
        (format!("GET {CONNECTORS}/c"), None),
        (format!("POST {CONNECTORS}/_create"), Some(app.connector())),
    ] {
        let (status, _) = app.call(&request, body).await;
        assert_eq!(status, 500, "{request}");
    }
    assert_eq!(std::fs::read(&file).expect("a file"), b"words");
}

#[rstest]
#[tokio::test]
async fn an_agent_whose_model_says_nothing_fails(#[future(awt)] app: App) {
    let mut connector = app.connector();
    connector["actions"][0]["request_body"] = json!("{\"input\": []}");
    connector["actions"][0]["pre_process_function"] = json!(null);
    app.model_of("silent", ("s", connector)).await;
    let agent = json!({
        "name": "a", "agent_id": "a", "type": "conversational",
        "llm": {"model_id": "silent", "parameters": {}},
        "parameters": {"_llm_interface": "openai/v1/chat/completions"},
    });
    app.done("POST /_plugins/_ml/agents/_register", agent).await;
    let question = json!({"parameters": {"question": "q"}});
    let (status, answer) = app
        .call("POST /_plugins/_ml/agents/a/_execute", Some(question))
        .await;
    assert_eq!(
        (status, &answer["error"]["details"]),
        (500, &json!("LLM returns wrong or empty tensors")),
        "{answer}"
    );
}
