use rstest::rstest;

use super::*;
use crate::{inputs::Outputs, steps, workflow::Workflow};

/// What the node does that is a `step`, takes `previous` outputs from the node `p`, and has these `inputs`.
fn act_of(step: &str, previous: &Value, inputs: &Value) -> Result<Act, Refusal> {
    let taken: Fields = previous
        .as_object()
        .unwrap()
        .keys()
        .map(|name| (name.clone(), json!(name)))
        .collect();
    let (node, outputs) = taken.iter().next().map_or_else(
        || (json!({}), Outputs::new()),
        |(name, _)| {
            let outputs = previous.as_object().unwrap().clone();
            (
                json!({"p": name}),
                Outputs::from([("p".to_owned(), outputs)]),
            )
        },
    );
    let node =
        json!({"id": "n", "type": step, "previous_node_inputs": node, "user_inputs": inputs});
    let workflow = Workflow::parse(&json!({"nodes": [node]})).unwrap();
    let sources = Sources {
        workflow: "w",
        node: &workflow.nodes[0],
        before: &outputs,
        shared: &Texts::new(),
        params: &Texts::new(),
    };
    act(steps::find(step).unwrap(), &sources)
}

/// The request of a step, as `METHOD /path?query`, its body and what it brings.
fn asked(step: &str, previous: &Value, inputs: &Value) -> (String, Value, Brings) {
    let Act::Ask(request, brings) = act_of(step, previous, inputs).unwrap() else {
        panic!("{step} asks for nothing");
    };
    let mut line = format!("{} /{}", request.method, request.path.join("/"));
    for (name, value) in &request.query {
        line.extend(["?", name, "=", value]);
    }
    (line, request.body.unwrap_or_default(), brings)
}

#[rstest]
#[case("create_index", json!({"index_name": "x", "configurations": {"a": 1}}), "PUT /x", json!({"a": 1}), "index_name")]
#[case("create_index", json!({"index_name": "x", "configurations": " "}), "PUT /x", json!(null), "index_name")]
#[case("create_ingest_pipeline", json!({"pipeline_id": "x", "configurations": {"a": "[\"b\"]", "c": [{"d": "[1"}, "[2]", "3"]}}), "PUT /_ingest/pipeline/x", json!({"a": ["b"], "c": [{"d": "[1"}, [2], "3"]}), "pipeline_id")]
#[case("update_ingest_pipeline", json!({"pipeline_id": "x", "configurations": ""}), "PUT /_ingest/pipeline/x", json!({}), "pipeline_id")]
#[case("create_search_pipeline", json!({"pipeline_id": "x", "configurations": ""}), "PUT /_search/pipeline/x", json!({}), "pipeline_id")]
#[case("update_search_pipeline", json!({"pipeline_id": "x", "configurations": ""}), "PUT /_search/pipeline/x", json!({}), "pipeline_id")]
#[case("delete_model", json!({"model_id": "x"}), "DELETE /_plugins/_ml/models/x", json!(null), "model_id")]
#[case("delete_connector", json!({"connector_id": "x"}), "DELETE /_plugins/_ml/connectors/x", json!(null), "connector_id")]
#[case("delete_agent", json!({"agent_id": "x"}), "DELETE /_plugins/_ml/agents/x", json!(null), "agent_id")]
fn a_step_is_a_request_that_brings_a_name(
    #[case] step: &str,
    #[case] inputs: Value,
    #[case] line: &str,
    #[case] body: Value,
    #[case] name: &str,
) {
    let wanted = (line.to_owned(), body, outputs(name, "x"));
    assert_eq!(asked(step, &json!({}), &inputs), wanted);
}

#[test]
fn a_model_is_deployed_and_undeployed() {
    let inputs = json!({"model_id": "x"});
    let path = "POST /_plugins/_ml/models/x";
    let deploy = (format!("{path}/_deploy"), json!(null), Brings::Task);
    assert_eq!(asked("deploy_model", &json!({}), &inputs), deploy);
    let undeploy = (
        format!("{path}/_undeploy"),
        json!(null),
        outputs("success", true),
    );
    assert_eq!(asked("undeploy_model", &json!({}), &inputs), undeploy);
}

#[rstest]
#[case::remote(
    "register_remote_model",
    json!({"name": "m", "connector_id": "c", "deploy": true, "interface": {"input": {}}}),
    "?deploy=true",
    json!({"name": "m", "connector_id": "c", "function_name": "remote", "interface": {"input": {}}}),
    Brings::Id("model_id", Some("register_model_status"))
)]
#[case::local(
    "register_local_pretrained_model",
    json!({"name": "m", "version": "1", "model_format": "ONNX", "deploy": "false"}),
    "",
    json!({"name": "m", "version": "1", "model_format": "ONNX"}),
    Brings::Task
)]
#[case::sparse(
    "register_local_sparse_encoding_model",
    json!({"name": "m", "version": "1", "model_format": "ONNX", "deploy": "true"}),
    "?deploy=true",
    json!({"name": "m", "version": "1", "model_format": "ONNX", "function_name": "SPARSE_ENCODING"}),
    Brings::Task
)]
#[case::custom(
    "register_local_custom_model",
    json!({"name": "m", "version": "1", "model_format": "ONNX", "function_name": "TEXT_EMBEDDING", "model_content_hash_value": "h", "url": "u",
        "model_config": {"all_config": "{}"}, "model_type": "bert", "embedding_dimension": "384", "framework_type": "f"}),
    "",
    json!({"name": "m", "version": "1", "model_format": "ONNX", "function_name": "TEXT_EMBEDDING", "model_content_hash_value": "h", "url": "u",
        "model_config": {"all_config": "{}", "model_type": "bert", "embedding_dimension": 384, "framework_type": "f"}}),
    Brings::Task
)]
fn a_model_is_registered(
    #[case] step: &str,
    #[case] inputs: Value,
    #[case] query: &str,
    #[case] body: Value,
    #[case] brings: Brings,
) {
    let line = format!("POST /_plugins/_ml/models/_register{query}");
    assert_eq!(asked(step, &json!({}), &inputs), (line, body, brings));
}

#[test]
fn a_connector_and_a_group_are_what_they_say() {
    let inputs = json!({
        "name": "c", "description": "d", "version": "1", "protocol": "http", "parameters": {"a": "b"},
        "credential": {"key": "test-token"}, "actions": [{"url": "u"}],
    });
    let line = "POST /_plugins/_ml/connectors/_create".to_owned();
    let wanted = (line, inputs.clone(), Brings::Id("connector_id", None));
    assert_eq!(asked("create_connector", &json!({}), &inputs), wanted);
    let inputs = json!({"name": "g"});
    let line = "POST /_plugins/_ml/model_groups/_register".to_owned();
    let brings = Brings::Id("model_group_id", Some("model_group_status"));
    assert_eq!(
        asked("register_model_group", &json!({}), &inputs),
        (line, inputs, brings)
    );
}

#[test]
fn an_agent_gets_the_model_and_the_tools_before_it() {
    let inputs = json!({"name": "a", "type": "flow", "llm": {"parameters": {"n": "1"}}, "memory": {"type": "x", "window_size": 5}});
    let (line, body, brings) = asked("register_agent", &json!({"model_id": "m"}), &inputs);
    assert_eq!(line, "POST /_plugins/_ml/agents/_register");
    assert_eq!(brings, Brings::Id("agent_id", None));
    assert_eq!(
        body,
        json!({"name": "a", "type": "flow", "tools": [], "llm": {"model_id": "m", "parameters": {"n": "1"}}, "memory": {"type": "x", "window_size": 5}})
    );
    let own = json!({"name": "a", "type": "flow", "llm": {"model_id": "own"}});
    let (_, body, _) = asked("register_agent", &json!({"model_id": "m"}), &own);
    assert_eq!(body["llm"], json!({"model_id": "own"}));
    let (_, body, _) = asked(
        "register_agent",
        &json!({}),
        &json!({"name": "a", "type": "flow"}),
    );
    assert_eq!(body.get("llm"), None);
}

#[test]
fn a_tool_is_told_to_the_agent() {
    let inputs = json!({"type": "MLModelTool", "name": "t", "parameters": {"prompt": "p"}});
    let act = act_of("create_tool", &json!({"model_id": "m"}), &inputs).unwrap();
    let tool =
        json!({"type": "MLModelTool", "name": "t", "parameters": {"prompt": "p", "model_id": "m"}});
    let Act::Rest(length, outputs) = act else {
        panic!("a tool is only told");
    };
    assert_eq!(
        (length, json!(outputs)),
        (Duration::ZERO, json!({"tools": tool}))
    );
}

#[test]
fn nothing_can_take_a_while() {
    let act = |inputs: &Value| act_of("noop", &json!({}), inputs);
    assert_eq!(
        act(&json!({})).unwrap(),
        Act::Rest(Duration::ZERO, Fields::new())
    );
    let rest = Act::Rest(Duration::from_secs(2), Fields::new());
    assert_eq!(act(&json!({"delay": "2s"})).unwrap(), rest);
    assert!(act(&json!({"delay": "x"})).is_err());
}

#[test]
fn documents_are_copied() {
    let inputs = json!({"source_index": "a, b", "destination_index": "c", "max_docs": "5", "refresh": false, "slices": "auto"});
    let (line, body, brings) = asked("reindex", &json!({}), &inputs);
    assert_eq!(line, "POST /_reindex?refresh=false?slices=auto");
    let wanted = json!({"source": {"index": ["a", "b"]}, "dest": {"index": "c"}, "max_docs": 5});
    assert_eq!(body, wanted);
    let said = json!({"destination_index": "c", "source_index": "a, b"});
    assert_eq!(brings, outputs("reindex", said));
}

#[test]
fn settings_have_their_whole_names() {
    let inputs =
        |configurations: Value| json!({"index_name": "x", "configurations": configurations});
    let settings =
        json!({"index": {"number_of_replicas": 1}, "refresh_interval": "5s", "index.knn": true});
    let act = act_of(
        "update_index",
        &json!({}),
        &inputs(json!({"settings": settings})),
    )
    .unwrap();
    let whole =
        json!({"index.number_of_replicas": 1, "index.refresh_interval": "5s", "index.knn": true});
    let Value::Object(whole) = whole else {
        unreachable!()
    };
    assert_eq!(act, Act::Settings("x".to_owned(), whole.clone()));
    let current = json!({"index.number_of_replicas": "1", "index.refresh_interval": "1s"});
    let changed = different("x", whole.clone(), &current).unwrap();
    assert_eq!(
        json!(changed),
        json!({"index.refresh_interval": "5s", "index.knn": true})
    );
    let refusal = different("x", whole.clone(), &whole.into()).unwrap_err();
    let reason = "Failed to update index settings for index x, no settings have been updated";
    assert_eq!(refusal, Refusal::bad(reason));
    for (given, why) in [
        (json!(""), "index configuration is not given"),
        (
            json!({"mappings": {}}),
            "settings are not found in the index configuration",
        ),
    ] {
        let refusal = act_of("update_index", &json!({}), &inputs(given)).unwrap_err();
        let reason = format!("Failed to update index settings for index x, {why}");
        assert_eq!(refusal, Refusal::bad(reason));
    }
}

#[test]
fn what_is_no_json_is_refused() {
    let inputs = json!({"index_name": "x", "configurations": "{"});
    let refusal = act_of("create_index", &json!({}), &inputs).unwrap_err();
    assert_eq!(refusal.status, 400);
    let begun = "Failed to parse the JSON in [configurations]: ";
    assert!(refusal.reason.starts_with(begun), "{}", refusal.reason);
}

#[rstest]
#[case("create_connector", Some("DELETE /_plugins/_ml/connectors/x"), false)]
#[case("register_agent", Some("DELETE /_plugins/_ml/agents/x"), false)]
#[case("deploy_model", Some("POST /_plugins/_ml/models/x/_undeploy"), false)]
#[case("register_remote_model", Some("DELETE /_plugins/_ml/models/x"), false)]
#[case("register_model_group", None, false)]
#[case("reindex", None, false)]
#[case("create_index", Some("DELETE /x"), true)]
#[case("create_ingest_pipeline", Some("DELETE /_ingest/pipeline/x"), true)]
#[case("create_search_pipeline", Some("DELETE /_search/pipeline/x"), true)]
fn what_a_step_made_can_go(#[case] step: &str, #[case] line: Option<&str>, #[case] guarded: bool) {
    let resource = Resource {
        workflow_step_name: step.to_owned(),
        workflow_step_id: "n".to_owned(),
        resource_type: "some_id".to_owned(),
        resource_id: "x".to_owned(),
    };
    let request = undo(&resource);
    let undone = request.map(|request| format!("{} /{}", request.method, request.path.join("/")));
    assert_eq!(undone.as_deref(), line);
    assert_eq!(is_guarded(&resource), guarded);
    assert_eq!(json!(kept(&resource)), json!({"some_id": "x"}));
}

#[test]
fn parameters_come_from_the_path_and_the_body() {
    let given = Texts::from([("a".to_owned(), "1".to_owned())]);
    let with = |body: Value| params(given.clone(), Some(&body));
    assert_eq!(
        json!(with(json!({"b": "2"})).unwrap()),
        json!({"a": "1", "b": "2"})
    );
    assert_eq!(params(given.clone(), None).unwrap(), given);
    for (body, reason) in [
        (json!([]), "Request body parsing failed"),
        (json!({"a": "2"}), "Duplicate key a"),
        (
            json!({"b": 2}),
            "Request body fields must have string values",
        ),
    ] {
        assert_eq!(with(body).unwrap_err(), Refusal::bad(reason));
    }
}
