//! `_plugins/_flow_framework` (ADR 0430), with the answers of OpenSearch 3.10.1.

use std::time::Duration;

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    CONNECTORS, MODELS,
    setup::{App, app, serve},
};

const FLOWS: &str = "/_plugins/_flow_framework/workflow";
const WAITS: &str = "wait_for_completion_timeout=20s";

fn template(nodes: &Value) -> Value {
    json!({"name": "t", "workflows": {"provision": {"nodes": nodes}}})
}

fn index(name: &str, replicas: usize) -> Value {
    let settings = json!({"index": {"number_of_replicas": replicas}});
    json!({"id": name, "type": "create_index", "user_inputs": {"index_name": name, "configurations": {"settings": settings}}})
}

fn pipeline(id: &str) -> Value {
    let set = json!({"set": {"field": "from", "value": "${{ i.index_name }}"}});
    let inputs = json!({"pipeline_id": id, "configurations": {"description": "${{who}}", "processors": [set]}});
    json!({"id": "p", "type": "create_ingest_pipeline", "previous_node_inputs": {"i": "index_name"}, "user_inputs": inputs})
}

fn text<'a>(answer: &'a Value, name: &str) -> &'a str {
    answer[name].as_str().unwrap_or_default()
}

impl App {
    /// Keeps `template` with `query`, and gives its id.
    async fn flow(&self, query: &str, template: Value) -> String {
        let (status, answer) = self
            .call(&format!("POST {FLOWS}?{query}"), Some(template))
            .await;
        assert!(matches!(status, 201 | 202), "{answer}");
        text(&answer, "workflow_id").to_owned()
    }

    async fn state(&self, id: &str) -> Value {
        self.seen(&format!("{FLOWS}/{id}/_status")).await
    }

    /// Why `request` is refused, and its status.
    async fn refused(&self, request: &str, body: Option<Value>) -> (u16, String) {
        let (status, answer) = self.call(request, body).await;
        (status, text(&answer, "error").to_owned())
    }

    async fn is_there(&self, path: &str) -> bool {
        self.call(&format!("GET {path}"), None).await.0 == 200
    }
}

#[rstest]
#[tokio::test]
async fn a_workflow_makes_what_its_template_says(#[future(awt)] app: App) {
    let mut first = index("x", 0);
    first["id"] = json!("i");
    let template = template(&json!([pipeline("p"), first]));
    let id = app.flow("", template).await;
    assert_eq!(app.state(&id).await["state"], "NOT_STARTED");
    let path = format!("POST {FLOWS}/{id}/_provision?{WAITS}");
    let (status, done) = app.call(&path, Some(json!({"who": "\"me\""}))).await;
    assert_eq!(
        (status, &done["state"]),
        (202, &json!("COMPLETED")),
        "{done}"
    );
    let made = json!([
        {"workflow_step_name": "create_index", "workflow_step_id": "i", "resource_type": "index_name", "resource_id": "x"},
        {"workflow_step_name": "create_ingest_pipeline", "workflow_step_id": "p", "resource_type": "pipeline_id", "resource_id": "p"},
    ]);
    assert_eq!(done["resources_created"], made);
    let kept = app.seen("/_ingest/pipeline/p").await;
    assert_eq!(kept["p"]["description"], "\"me\"");
    assert_eq!(kept["p"]["processors"][0]["set"]["value"], "x");
    let (status, reason) = app.refused(&path, None).await;
    assert_eq!(status, 400);
    assert!(
        reason.starts_with("The workflow provisioning state is DONE"),
        "{reason}"
    );

    let deprovision = format!("POST {FLOWS}/{id}/_deprovision");
    let guarded = "These resources require the allow_delete parameter to deprovision: [index_name x, pipeline_id p].";
    assert_eq!(
        app.refused(&deprovision, None).await,
        (403, guarded.to_owned())
    );
    let guarded =
        "These resources require the allow_delete parameter to deprovision: [index_name x].";
    let some = format!("{deprovision}?allow_delete=p");
    assert_eq!(app.refused(&some, None).await, (403, guarded.to_owned()));
    assert!(!app.is_there("/_ingest/pipeline/p").await);
    assert!(app.is_there("/x").await);
    let (status, answer) = app
        .call(&format!("{deprovision}?allow_delete=x"), None)
        .await;
    assert_eq!((status, answer), (200, json!({"workflow_id": id})));
    assert!(!app.is_there("/x").await);
    assert_eq!(
        app.state(&id).await,
        json!({"workflow_id": id, "state": "NOT_STARTED"})
    );
}

#[rstest]
#[tokio::test]
async fn a_workflow_sets_up_an_agent(#[future(awt)] app: App) {
    let mut connector = app.connector();
    connector["version"] = json!("1");
    let nodes = json!([
        {"id": "c", "type": "create_connector", "user_inputs": connector},
        {"id": "g", "type": "register_model_group", "user_inputs": {"name": "group"}},
        {"id": "m", "type": "register_remote_model", "previous_node_inputs": {"c": "connector_id", "g": "model_group_id"},
            "user_inputs": {"name": "m", "deploy": true}},
        {"id": "t", "type": "create_tool", "previous_node_inputs": {"m": "model_id"}, "user_inputs": {"type": "MLModelTool"}},
        {"id": "a", "type": "register_agent", "previous_node_inputs": {"t": "tools"}, "user_inputs": {"name": "a", "type": "flow"}},
    ]);
    let id = app
        .flow(&format!("provision=true&{WAITS}"), template(&nodes))
        .await;
    let state = app.state(&id).await;
    assert_eq!(state["state"], "COMPLETED", "{state}");
    let made = state["resources_created"].as_array().expect("a list");
    let ids: Vec<(&str, &str)> = made
        .iter()
        .map(|made| (text(made, "workflow_step_name"), text(made, "resource_id")))
        .collect();
    let names: Vec<&str> = ids.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names,
        [
            "create_connector",
            "register_model_group",
            "register_remote_model",
            "deploy_model",
            "register_agent"
        ]
    );
    let model = app.seen(&format!("{MODELS}/{}", ids[2].1)).await;
    assert_eq!(
        (&model["model_state"], text(&model, "connector_id")),
        (&json!("DEPLOYED"), ids[0].1)
    );
    assert_eq!(text(&model, "model_group_id"), ids[1].1);
    let agent = app
        .seen(&format!("/_plugins/_ml/agents/{}", ids[4].1))
        .await;
    assert_eq!(agent["tools"][0]["parameters"]["model_id"], ids[2].1);

    // Neither the API nor a search shows the credential, which the connector has.
    let shown = app.seen(&format!("{FLOWS}/{id}")).await;
    let all = json!({"query": {"match_all": {}}});
    let found = app.done(&format!("POST {FLOWS}/_search"), all).await;
    assert_eq!(found["hits"]["total"]["value"], 1);
    for shown in [shown, found] {
        assert!(!shown.to_string().contains("test-token"), "{shown}");
    }

    let (status, _) = app
        .call(&format!("POST {FLOWS}/{id}/_deprovision"), None)
        .await;
    assert_eq!(status, 200);
    assert!(!app.is_there(&format!("{MODELS}/{}", ids[2].1)).await);
    assert!(!app.is_there(&format!("{CONNECTORS}/{}", ids[0].1)).await);
    assert!(
        app.is_there(&format!("/_plugins/_ml/model_groups/{}", ids[1].1))
            .await
    );
}

#[rstest]
#[tokio::test]
async fn a_changed_template_does_only_what_is_new(#[future(awt)] app: App) {
    let first = template(&json!([index("x", 0)]));
    let id = app
        .flow(&format!("provision=true&{WAITS}"), first.clone())
        .await;
    let put = format!("PUT {FLOWS}/{id}?reprovision=true&{WAITS}");
    let same = "Template does not contain any modifications".to_owned();
    assert_eq!(app.refused(&put, Some(first)).await, (400, same));
    let second = template(&json!([index("x", 1), index("y", 0)]));
    let (status, done) = app.call(&put, Some(second.clone())).await;
    assert_eq!(
        (status, &done["state"]),
        (202, &json!("COMPLETED")),
        "{done}"
    );
    assert_eq!(done["resources_created"].as_array().map(Vec::len), Some(2));
    let settings = app.seen("/x/_settings").await;
    assert_eq!(
        settings["x"]["settings"]["index"]["number_of_replicas"],
        "1"
    );
    assert!(app.is_there("/y").await);
    let update = format!("PUT {FLOWS}/{id}");
    let (status, _) = app.refused(&update, Some(second)).await;
    assert_eq!(status, 400);
    let (status, _) = app
        .call(
            &format!("{update}?update_fields=true"),
            Some(json!({"description": "d"})),
        )
        .await;
    assert_eq!(status, 201);
    assert_eq!(app.seen(&format!("{FLOWS}/{id}")).await["description"], "d");
}

#[rstest]
#[tokio::test]
async fn a_step_that_fails_is_the_last(#[future(awt)] app: App) {
    app.call("PUT /x", None).await;
    let nodes = template(&json!([index("w", 0), index("x", 0), index("y", 0)]));
    let query = format!("POST {FLOWS}?provision=true&{WAITS}");
    let (status, reason) = app.refused(&query, Some(nodes.clone())).await;
    assert_eq!(status, 400);
    assert!(
        reason.starts_with("WorkflowStepException during step x, index [x"),
        "{reason}"
    );
    assert!(
        reason.ends_with("already exists, restStatus: BAD_REQUEST"),
        "{reason}"
    );
    assert!(!app.is_there("/y").await);
    let failed = json!({"query": {"term": {"state": "FAILED"}}});
    let found = app
        .done(&format!("POST {FLOWS}/state/_search"), failed)
        .await;
    let hit = &found["hits"]["hits"][0]["_source"];
    assert_eq!(
        (text(hit, "error"), text(hit, "provisioning_progress")),
        (reason.as_str(), "FAILED")
    );
    assert_eq!(hit["resources_created"][0]["resource_id"], "w");

    let model = json!([{"id": "m", "type": "deploy_model", "user_inputs": {"model_id": "nix"}}]);
    let reason = "WorkflowStepException during step m, Failed to find model, restStatus: NOT_FOUND";
    let missing = app.refused(&query, Some(template(&model))).await;
    assert_eq!(missing, (404, reason.to_owned()));
}

#[rstest]
#[tokio::test]
async fn a_request_waits_only_as_long_as_it_says(#[future(awt)] mut app: App) {
    let nap = |delay: &str, most: &str| {
        let inputs = json!({"delay": delay, "node_timeout": most});
        template(&json!([{"id": "n", "type": "noop", "user_inputs": inputs}]))
    };
    let query = "provision=true&wait_for_completion_timeout=1ms";
    let id = app.flow(query, nap("60s", "90s")).await;
    let state = app.state(&id).await;
    assert_eq!(state["state"], "PROVISIONING");
    let (status, reason) = app
        .refused(&format!("POST {FLOWS}/{id}/_deprovision"), None)
        .await;
    assert_eq!(status, 400);
    assert!(
        reason.contains("while its provisioning state is IN_PROGRESS"),
        "{reason}"
    );
    let late = app
        .refused(
            &format!("POST {FLOWS}?provision=true&{WAITS}"),
            Some(nap("60s", "10ms")),
        )
        .await;
    let reason = "OpenSearchTimeoutException during step n, The step took longer than 10ms, restStatus: INTERNAL_SERVER_ERROR";
    assert_eq!(late, (500, reason.to_owned()));

    // Nobody goes on with it after a restart.
    app.server = serve(&app.data);
    let state = app.state(&id).await;
    assert_eq!(state["state"], "FAILED");
    assert_eq!(
        state["error"],
        "The node that carried out the workflow stopped"
    );
    assert_eq!(app.seen(&format!("{FLOWS}/{id}")).await["name"], "t");
}

#[rstest]
#[tokio::test]
async fn a_workflow_ends_when_nobody_waits_for_it(#[future(awt)] app: App) {
    let id = app
        .flow("provision=true", template(&json!([index("x", 0)])))
        .await;
    for _ in 0..200 {
        if app.state(&id).await["state"] == "COMPLETED" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(app.state(&id).await["state"], "COMPLETED");
    assert!(app.is_there("/x").await);
}

#[rstest]
#[tokio::test]
async fn a_use_case_sets_up_a_search(#[future(awt)] app: App) {
    app.model().await;
    let body = json!({
        "create_ingest_pipeline.model_id": "m",
        "create_index.settings.number_of_shards": "1",
        "text_embedding.field_map.output.dimension": "3",
    });
    let query = format!("use_case=hybrid_search&provision=true&{WAITS}");
    let id = app.flow(&query, body).await;
    let state = app.state(&id).await;
    assert_eq!(state["state"], "COMPLETED", "{state}");
    let path = "PUT /my-nlp-index/_doc/1?refresh=true";
    let (status, _) = app.call(path, Some(json!({"passage_text": "hello"}))).await;
    assert_eq!(status, 201);
    let parts = json!([{"match": {"passage_text": "hello"}}, {"neural": {"passage_embedding": {"query_text": "hallo", "model_id": "m", "k": 1}}}]);
    let search = json!({"query": {"hybrid": {"queries": parts}}});
    let found = app.done("POST /my-nlp-index/_search", search).await;
    assert_eq!(found["hits"]["hits"][0]["_id"], "1", "{found}");
}

#[rstest]
#[case::known_ones(
    "reprovision=true",
    "You can not use the reprovision parameter to create a new template."
)]
#[case::fields(
    "update_fields=true&provision=true",
    "You can not use both the provision and update_fields parameters in the same request."
)]
#[case::fields_of_nothing("update_fields=true", "A template object requires a name.")]
#[case::a_wait_for_nothing(
    "wait_for_completion_timeout=1s",
    "Request parameter 'wait_for_completion_timeout' is not allowed unless the 'provision' or 'reprovision' parameter is set to true."
)]
#[case::other_ones("who=me", "Only the parameters [")]
#[tokio::test]
async fn parameters_that_do_not_go_together_are_refused(
    #[future(awt)] app: App,
    #[case] query: &str,
    #[case] begun: &str,
) {
    let path = format!("POST {FLOWS}?{query}");
    let (status, reason) = app.refused(&path, Some(template(&json!([])))).await;
    assert_eq!(status, 400);
    assert!(reason.starts_with(begun), "{reason}");
}

#[rstest]
#[tokio::test]
async fn a_cluster_can_be_without_workflows(#[future(awt)] app: App) {
    let id = app
        .flow(
            "validation=none",
            template(&json!([{"id": "a", "type": "nix"}])),
        )
        .await;
    let set = async |settings: Value| {
        app.done("PUT /_cluster/settings", json!({"transient": settings}))
            .await;
    };
    set(json!({"plugins.flow_framework.max_workflows": 1})).await;
    let create = format!("POST {FLOWS}");
    let one = || Some(template(&json!([index("x", 0)])));
    let full = (400, "Maximum workflows limit reached: 1".to_owned());
    assert_eq!(app.refused(&create, one()).await, full);
    set(json!({"plugins.flow_framework.enabled": false})).await;
    let begun = "This API is disabled. To enable it, ";
    let end = "[plugins.flow_framework.enabled] to true.";
    assert_eq!(
        app.refused(&create, one()).await,
        (403, format!("{begun}set {end}"))
    );
    let off = (403, format!("{begun}update the setting {end}"));
    for request in [
        format!("GET {FLOWS}/{id}"),
        format!("GET {FLOWS}/{id}/_status"),
        format!("GET {FLOWS}/_steps"),
        format!("GET {FLOWS}/_search"),
        format!("GET {FLOWS}/state/_search"),
        format!("PUT {FLOWS}/{id}"),
        format!("DELETE {FLOWS}/{id}"),
        format!("POST {FLOWS}/{id}/_provision"),
        format!("POST {FLOWS}/{id}/_deprovision"),
    ] {
        assert_eq!(app.refused(&request, None).await, off, "{request}");
    }
}

#[cfg(unix)]
#[rstest]
#[tokio::test]
async fn only_the_user_of_the_process_reads_the_file(#[future(awt)] app: App) {
    use std::os::unix::fs::PermissionsExt as _;
    app.flow("", template(&json!([index("x", 0)]))).await;
    let dir = std::fs::metadata(app.data.path().join("_flow")).expect("a directory");
    assert_eq!(dir.permissions().mode() & 0o077, 0);
}
