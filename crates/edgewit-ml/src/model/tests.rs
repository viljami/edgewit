use rstest::rstest;

use super::*;

fn embedding() -> Value {
    json!({"model_type": "text_embedding", "embedding_dimension": 3, "framework_type": "sentence_transformers",
        "additional_config": {"space_type": "l2"}})
}

fn body(changes: &Value) -> Value {
    let mut body = json!({"name": "m", "function_name": "remote", "connector_id": "c"});
    for (name, value) in changes.as_object().unwrap() {
        body[name] = value.clone();
    }
    body
}

fn own() -> Value {
    json!({"name": "c", "version": 1, "protocol": "http", "credential": {"key": "test-token"},
        "actions": [{"action_type": "predict", "method": "POST", "url": "https://x/"}]})
}

fn model(changes: &Value) -> Model {
    let wanted = Registration::read(&body(changes)).unwrap();
    Model::new(wanted, "g".to_owned(), 2, 10)
}

#[test]
fn a_model_shows_what_it_is() {
    let expected = json!({"name": "m", "model_group_id": "g", "algorithm": "REMOTE", "model_version": "2",
        "model_state": "REGISTERED", "created_time": 10, "last_updated_time": 10, "is_hidden": false,
        "connector_id": "c"});
    assert_eq!(model(&json!({})).show(), expected);

    let whole = json!({"description": "d", "is_enabled": false, "model_config": embedding(),
        "deploy_setting": {"is_auto_deploy_enabled": false}, "connector_id": null, "connector": own()});
    let shown = model(&whole).show();
    let mut config = embedding();
    config["framework_type"] = json!("SENTENCE_TRANSFORMERS");
    assert_eq!(shown["model_config"], config);
    let setting = json!({"is_auto_deploy_enabled": false, "model_ttl_minutes": -1});
    assert_eq!(shown["deploy_setting"], setting);
    assert_eq!(
        (&shown["description"], &shown["is_enabled"]),
        (&json!("d"), &json!(false))
    );
    assert_eq!(shown["connector"]["name"], "c");
    assert!(!shown.to_string().contains("test-token"));
}

#[test]
fn a_model_shows_where_it_runs() {
    let mut model = model(&json!({}));
    assert!(!model.undeploy(15));
    model.deploy("n", 20);
    let shown = model.show();
    let expected = json!({"name": "m", "model_group_id": "g", "algorithm": "REMOTE", "model_version": "2",
        "model_state": "DEPLOYED", "created_time": 10, "last_updated_time": 20, "last_deployed_time": 20,
        "auto_redeploy_retry_times": 0, "planning_worker_node_count": 1, "current_worker_node_count": 1,
        "planning_worker_nodes": ["n"], "deploy_to_all_nodes": true, "is_hidden": false, "connector_id": "c"});
    assert_eq!(shown, expected);

    assert!(model.undeploy(30));
    let shown = model.show();
    assert_eq!(shown["model_state"], "UNDEPLOYED");
    assert_eq!(shown["current_worker_node_count"], 0);
    assert_eq!(shown.get("planning_worker_nodes"), None);
    assert_eq!(shown["last_updated_time"], 30);
}

#[rstest]
#[case::no_name(json!({"name": null, "function_name": null}), "model name is null")]
#[case::no_format(json!({"function_name": null}), "model format is null")]
#[case::unknown_format(json!({"function_name": "text_embedding", "model_format": "h5"}), "Wrong model format")]
#[case::no_version(
    json!({"function_name": null, "model_format": "ONNX"}),
    "A model without [url] is a pretrained one, which needs its [version]"
)]
#[case::no_config(
    json!({"function_name": null, "model_format": "ONNX", "url": "https://x/m.zip"}),
    "model config is null"
)]
#[case::no_dimension_inside(
    json!({"function_name": null, "model_format": "ONNX", "url": "https://x/m.zip", "connector_id": null,
        "model_config": {"model_type": "bert", "framework_type": "sentence_transformers"}}),
    "embedding dimension is null"
)]
#[case::no_framework_inside(
    json!({"function_name": null, "model_format": "ONNX", "url": "https://x/m.zip", "connector_id": null,
        "model_config": {"model_type": "bert", "embedding_dimension": 3}}),
    "framework type is null"
)]
#[case::a_connector_too(
    json!({"function_name": null, "model_format": "ONNX", "version": "1"}),
    "A connector or connector_id can only be used with function_name [REMOTE], but this request uses [TEXT_EMBEDDING]."
)]
#[case::unknown_function(json!({"function_name": "zork"}), "Wrong function name")]
#[case::local_function(
    json!({"function_name": "kmeans"}),
    "[function_name] KMEANS is not supported by Edgewit"
)]
#[case::no_connector(
    json!({"connector_id": null}),
    "You must provide connector content when creating a remote model without connector id!"
)]
#[case::an_empty_connector(
    json!({"connector_id": null, "connector": null}),
    "You must provide connector content when creating a remote model without connector id!"
)]
#[case::guardrails(json!({"guardrails": {}}), "[guardrails] is not supported by Edgewit")]
#[case::no_type(json!({"model_config": {}}), "model type is null")]
#[case::no_dimension(
    json!({"model_config": {"model_type": "TEXT_EMBEDDING"}}),
    "Embedding dimension must be provided for remote text embedding model"
)]
#[case::no_framework(
    json!({"model_config": {"model_type": "text_embedding", "embedding_dimension": 3}}),
    "Framework type must be provided for remote text embedding model"
)]
#[case::no_space(
    json!({"model_config": {"model_type": "text_embedding", "embedding_dimension": 3, "framework_type": "x"}}),
    "Space type must be provided in additional_config for remote text embedding model"
)]
fn a_model_that_cannot_be_used_is_refused(#[case] changes: Value, #[case] reason: &str) {
    let refused = Registration::read(&body(&changes)).unwrap_err();
    assert_eq!(refused, Refusal::bad(reason));
}

#[test]
fn an_update_changes_what_it_names() {
    let mut model = model(&json!({"model_config": embedding(), "description": "d"}));
    let changes = json!({"name": "n", "is_enabled": false, "connector_id": "c2",
        "deploy_setting": {"is_auto_deploy_enabled": true}, "model_config": {"embedding_dimension": 4}});
    model.update(&changes, 20).unwrap();
    let shown = model.show();
    assert_eq!(
        (&shown["name"], &shown["description"], &shown["is_enabled"]),
        (&json!("n"), &json!("d"), &json!(false))
    );
    assert_eq!(shown["connector_id"], "c2");
    assert_eq!(shown["model_config"]["embedding_dimension"], 4);
    assert_eq!(
        shown["model_config"]["framework_type"],
        "SENTENCE_TRANSFORMERS"
    );
    assert_eq!(shown["last_updated_time"], 20);
    model.update(&json!({"description": "e"}), 30).unwrap();
    let after = model.show();
    assert_eq!(
        (
            &after["description"],
            &after["is_enabled"],
            &after["deploy_setting"]
        ),
        (&json!("e"), &json!(false), &shown["deploy_setting"])
    );
}

#[test]
fn a_connector_of_its_own_is_updated_in_place() {
    let mut model = model(&json!({"connector_id": null, "connector": own()}));
    let changes = json!({"connector": {"parameters": {"q": "r"}}});
    model.update(&changes, 20).unwrap();
    assert_eq!(model.show()["connector"]["parameters"]["q"], "r");
}

#[rstest]
#[case::id_for_its_own(
    json!({"connector_id": null, "connector": own()}),
    json!({"connector_id": "c"}),
    "This remote does not have a connector_id field, maybe it uses an internal connector."
)]
#[case::own_for_an_id(
    json!({}), json!({"connector": {}}), "The model has no connector of its own: change the connector [c]"
)]
#[case::both(
    json!({}),
    json!({"connector": {}, "connector_id": "c"}),
    "Model cannot have both stand-alone connector and internal connector. Please check your update input body."
)]
fn a_model_keeps_its_kind_of_connector(
    #[case] changes: Value,
    #[case] update: Value,
    #[case] reason: &str,
) {
    let refused = model(&changes).update(&update, 20).unwrap_err();
    assert_eq!(refused, Refusal::status(400, reason));
}

#[rstest]
#[case::by_the_cluster(json!({}), true, Ok(()))]
#[case::not_by_the_cluster(json!({}), false, Err(400))]
#[case::by_the_model(json!({"deploy_setting": {"is_auto_deploy_enabled": true}}), false, Ok(()))]
#[case::not_by_the_model(json!({"deploy_setting": {"is_auto_deploy_enabled": false}}), true, Err(400))]
#[case::turned_off(json!({"is_enabled": false}), true, Err(403))]
#[case::turned_on(json!({"is_enabled": true}), true, Ok(()))]
fn a_call_deploys_a_model_unless_that_is_turned_off(
    #[case] changes: Value,
    #[case] auto: bool,
    #[case] expected: Result<(), u16>,
) {
    let model = model(&changes);
    let checked = model.check_call("m", auto);
    assert_eq!(checked.map_err(|refusal| refusal.status), expected);
}

#[test]
fn a_deployed_model_can_be_called() {
    let mut model = model(&json!({}));
    model.deploy("n", 20);
    assert_eq!(model.check_call("m", false), Ok(()));
}
