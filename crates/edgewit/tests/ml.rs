//! `_plugins/_ml` (ADR 0340), with the answers of OpenSearch 3.10.1, and a model server of this process.

use std::sync::{Arc, Mutex};

use axum::{Json, Router, extract::State, http::HeaderMap, http::Method, routing::post};
use axum_test::TestServer;
use edgewit::node::Node;
use edgewit_core::{catalog::Catalog, engine::Engine};
use insta::assert_json_snapshot;
use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;

const CONNECTORS: &str = "/_plugins/_ml/connectors";
const MODELS: &str = "/_plugins/_ml/models";
const GROUPS: &str = "/_plugins/_ml/model_groups";
const TASKS: &str = "/_plugins/_ml/tasks";

/// What the model server was sent.
type Heard = Arc<Mutex<Vec<(HeaderMap, Value)>>>;

struct App {
    server: TestServer,
    data: TempDir,
    /// The URL of the model server.
    url: String,
    heard: Heard,
}

/// Embeds each text as its length.
async fn embeddings(
    State(heard): State<Heard>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    let texts = body["input"].as_array().cloned().unwrap_or_default();
    heard.lock().expect("a lock").push((headers, body));
    let data = texts.iter().enumerate().map(|(index, text)| {
        let length = text.as_str().map_or(0, str::len);
        json!({"index": index, "embedding": [length, 0.5, -1.25]})
    });
    Json(json!({"data": data.collect::<Vec<Value>>()}))
}

fn serve(data: &TempDir) -> TestServer {
    let catalog = Catalog::open(data.path()).expect("a catalog");
    let engine = Engine::new(Arc::new(catalog), data.path(), 15 << 20);
    let node = Node {
        data_dir: data.path().to_owned(),
        ..Node::default()
    };
    TestServer::new(edgewit::app_with(Arc::new(engine), Arc::new(node)))
}

/// A node that trusts the model server.
#[fixture]
async fn app() -> App {
    let heard = Heard::default();
    let models = Router::new()
        .route("/embeddings", post(embeddings))
        .with_state(Arc::clone(&heard));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("an address").port();
    tokio::spawn(async move { axum::serve(listener, models).await });
    let data = tempfile::tempdir().expect("a directory");
    let app = App {
        server: serve(&data),
        data,
        url: format!("http://127.0.0.1:{port}/embeddings"),
        heard,
    };
    let settings = json!({"transient": {
        "plugins.ml_commons.trusted_connector_endpoints_regex": ["http://127\\.0\\.0\\.1:.*"],
        "plugins.ml_commons.connector.private_ip_enabled": true,
    }});
    app.done("PUT /_cluster/settings", settings).await;
    app
}

impl App {
    async fn call(&self, request: &str, body: Option<Value>) -> (u16, Value) {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let method = Method::from_bytes(method.as_bytes()).expect("a method");
        let mut request = self.server.method(method, path);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let answer = request.await;
        let text = answer.text();
        let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
        (answer.status_code().as_u16(), body)
    }

    /// The answer of a request that works.
    async fn done(&self, request: &str, body: Value) -> Value {
        let (status, answer) = self.call(request, Some(body)).await;
        assert_eq!(status, 200, "{request}: {answer}");
        answer
    }

    async fn seen(&self, path: &str) -> Value {
        let (status, answer) = self.call(&format!("GET {path}"), None).await;
        assert_eq!(status, 200, "{path}: {answer}");
        answer
    }

    fn connector(&self) -> Value {
        json!({
            "name": "embedder", "description": "Embeds", "version": 1, "protocol": "http",
            "parameters": {"model": "small"},
            "credential": {"key": "test-token"},
            "actions": [{
                "action_type": "predict", "method": "POST", "url": self.url,
                "headers": {"Authorization": "Bearer ${credential.key}"},
                "request_body": "{\"input\": ${parameters.input}, \"model\": \"${parameters.model}\"}",
                "pre_process_function": "connector.pre_process.openai.embedding",
                "post_process_function": "connector.post_process.openai.embedding",
            }],
        })
    }

    /// Makes the connector `c`, and the model `m` that uses it.
    async fn model(&self) {
        let mut connector = self.connector();
        connector["connector_id"] = json!("c");
        self.done(&format!("POST {CONNECTORS}/_create"), connector)
            .await;
        let model =
            json!({"name": "m", "model_id": "m", "function_name": "remote", "connector_id": "c"});
        self.done(&format!("POST {MODELS}/_register"), model).await;
    }
}

fn reason(answer: &Value) -> &str {
    answer["error"]["reason"].as_str().unwrap_or_default()
}

#[rstest]
#[tokio::test]
async fn a_connector_is_made_changed_and_removed(#[future(awt)] app: App) {
    let answer = app
        .done(&format!("POST {CONNECTORS}/_create"), app.connector())
        .await;
    let id = answer["connector_id"].as_str().expect("an id");
    let one = format!("{CONNECTORS}/{id}");
    let mut shown = app.seen(&one).await;
    assert_eq!(shown["actions"][0]["url"], json!(app.url));
    shown["actions"][0]["url"] = json!("[url]");
    assert_json_snapshot!(shown, {".created_time" => "[time]", ".last_updated_time" => "[time]"}, @r#"
    {
      "actions": [
        {
          "action_type": "PREDICT",
          "headers": {
            "Authorization": "Bearer ${credential.key}"
          },
          "method": "POST",
          "post_process_function": "connector.post_process.openai.embedding",
          "pre_process_function": "connector.pre_process.openai.embedding",
          "request_body": "{\"input\": ${parameters.input}, \"model\": \"${parameters.model}\"}",
          "url": "[url]"
        }
      ],
      "created_time": "[time]",
      "description": "Embeds",
      "last_updated_time": "[time]",
      "name": "embedder",
      "parameters": {
        "model": "small"
      },
      "protocol": "http",
      "version": "1"
    }
    "#);
    let answer = app
        .done(&format!("PUT {one}"), json!({"name": "new"}))
        .await;
    let expected = json!({"_index": ".plugins-ml-connector", "_id": id, "_version": 2, "result": "updated",
        "forced_refresh": true, "_shards": {"total": 1, "successful": 1, "failed": 0}, "_seq_no": 1,
        "_primary_term": 1});
    assert_eq!(answer, expected);
    assert_eq!(app.seen(&one).await["name"], "new");
    let (status, answer) = app.call(&format!("DELETE {one}"), None).await;
    assert_eq!((status, &answer["result"]), (200, &json!("deleted")));
    let (status, answer) = app.call(&format!("GET {one}"), None).await;
    let gone = format!("Failed to find connector with the provided connector id: {id}");
    assert_eq!((status, reason(&answer)), (404, gone.as_str()));
}

#[rstest]
#[tokio::test]
async fn a_model_embeds_texts(#[future(awt)] app: App) {
    app.model().await;
    let shown = app.seen(&format!("{MODELS}/m")).await;
    assert_eq!(
        (&shown["algorithm"], &shown["model_state"]),
        (&json!("REMOTE"), &json!("REGISTERED"))
    );
    let texts = json!({"text_docs": ["one \"q\"", "two"]});
    let path = "POST /_plugins/_ml/_predict/text_embedding/m";
    let answer = app.done(path, texts).await;
    assert_json_snapshot!(answer, @r#"
    {
      "inference_results": [
        {
          "output": [
            {
              "data": [
                7,
                0.5,
                -1.25
              ],
              "data_type": "FLOAT32",
              "name": "sentence_embedding",
              "shape": [
                3
              ]
            },
            {
              "data": [
                3,
                0.5,
                -1.25
              ],
              "data_type": "FLOAT32",
              "name": "sentence_embedding",
              "shape": [
                3
              ]
            }
          ],
          "status_code": 200
        }
      ]
    }
    "#);
    let input = json!({"parameters": {"input": ["hello"], "model": "large"}});
    let answer = app.done(&format!("POST {MODELS}/m/_predict"), input).await;
    let output = &answer["inference_results"][0]["output"];
    assert_eq!(output[0]["data"], json!([5, 0.5, -1.25]));
    let heard = app.heard.lock().expect("a lock").clone();
    let sent: Vec<&Value> = heard.iter().map(|(_, body)| body).collect();
    assert_eq!(
        sent,
        [
            &json!({"input": ["one \"q\"", "two"], "model": "small"}),
            &json!({"input": ["hello"], "model": "large"})
        ]
    );
    assert_eq!(heard[0].0["authorization"], "Bearer test-token");
}

#[rstest]
#[tokio::test]
async fn a_model_is_deployed_undeployed_and_removed(#[future(awt)] app: App) {
    app.model().await;
    let one = format!("{MODELS}/m");
    let (_, task) = app.call(&format!("POST {one}/_deploy"), None).await;
    assert_eq!(
        (&task["task_type"], &task["status"]),
        (&json!("DEPLOY_MODEL"), &json!("COMPLETED"))
    );
    let id = task["task_id"].as_str().expect("an id");
    let kept = app.seen(&format!("{TASKS}/{id}")).await;
    assert_eq!(
        (&kept["model_id"], &kept["state"]),
        (&json!("m"), &json!("COMPLETED"))
    );
    assert_eq!(app.seen(&one).await["model_state"], "DEPLOYED");
    let (status, answer) = app.call(&format!("DELETE {one}"), None).await;
    let deployed = "Model cannot be deleted in deploying or deployed state. Try undeploy model first then delete";
    assert_eq!((status, reason(&answer)), (400, deployed));
    let (_, answer) = app.call(&format!("POST {one}/_undeploy"), None).await;
    let nodes = answer.as_object().expect("an object");
    let stats = nodes.values().next().map(|node| &node["stats"]);
    assert_eq!(stats, Some(&json!({"m": "undeployed"})));
    let body = json!({"model_ids": ["m", "gone"]});
    let answer = app.done(&format!("POST {MODELS}/_undeploy"), body).await;
    let nodes = answer.as_object().expect("an object");
    let stats = nodes.values().next().map(|node| &node["stats"]);
    assert_eq!(stats, Some(&json!({"m": "not_found", "gone": "not_found"})));
    let (status, answer) = app.call(&format!("DELETE {CONNECTORS}/c"), None).await;
    assert_eq!(status, 409, "{answer}");
    let (status, _) = app.call(&format!("DELETE {one}"), None).await;
    assert_eq!(status, 200);
    let (status, _) = app.call(&format!("DELETE {CONNECTORS}/c"), None).await;
    assert_eq!(status, 200);
    let (status, answer) = app.call(&format!("DELETE {TASKS}/{id}"), None).await;
    assert_eq!((status, &answer["result"]), (200, &json!("deleted")));
}

#[rstest]
#[tokio::test]
async fn a_model_can_be_deployed_as_it_is_registered(#[future(awt)] app: App) {
    let model = json!({"name": "m", "model_id": "m", "function_name": "remote", "connector": app.connector()});
    app.done(&format!("POST {MODELS}/_register?deploy=true"), model)
        .await;
    assert_eq!(
        app.seen(&format!("{MODELS}/m")).await["model_state"],
        "DEPLOYED"
    );
}

#[rstest]
#[tokio::test]
async fn a_call_deploys_a_model_only_when_the_cluster_lets_it(#[future(awt)] app: App) {
    app.model().await;
    let settings = json!({"transient": {"plugins.ml_commons.model_auto_deploy.enable": false}});
    app.done("PUT /_cluster/settings", settings).await;
    let predict = format!("POST {MODELS}/m/_predict");
    let input = json!({"parameters": {"input": ["a"]}});
    let (status, answer) = app.call(&predict, Some(input.clone())).await;
    assert_eq!(status, 400, "{answer}");
    app.call(&format!("POST {MODELS}/m/_deploy"), None).await;
    app.done(&predict, input).await;
}

#[rstest]
#[tokio::test]
async fn a_group_is_made_changed_and_removed(#[future(awt)] app: App) {
    let body = json!({"name": "g", "description": "x"});
    let answer = app.done(&format!("POST {GROUPS}/_register"), body).await;
    let id = answer["model_group_id"].as_str().expect("an id");
    let one = format!("{GROUPS}/{id}");
    app.done(&format!("PUT {one}"), json!({"name": "g2"})).await;
    let shown = app.seen(&one).await;
    assert_eq!(
        (&shown["name"], &shown["access"], &shown["latest_version"]),
        (&json!("g2"), &json!("public"), &json!(0))
    );
    let (status, answer) = app.call(&format!("DELETE {one}"), None).await;
    assert_eq!((status, &answer["result"]), (200, &json!("deleted")));
}

#[rstest]
#[tokio::test]
async fn each_kind_is_searched(#[future(awt)] app: App) {
    app.model().await;
    // A group is written again when it gets a model.
    for (path, index, id, version) in [
        (CONNECTORS, ".plugins-ml-connector", Some("c"), 1),
        (MODELS, ".plugins-ml-model", Some("m"), 1),
        (GROUPS, ".plugins-ml-model-group", None, 2),
        (TASKS, ".plugins-ml-task", None, 1),
    ] {
        for method in ["GET", "POST"] {
            let body = json!({"query": {"match_all": {}}});
            let answer = app.done(&format!("{method} {path}/_search"), body).await;
            assert_eq!(answer["hits"]["total"]["value"], 1, "{path}");
            let hit = &answer["hits"]["hits"][0];
            assert_eq!(hit["_index"], index);
            assert_eq!(
                (&hit["_version"], &hit["_seq_no"]),
                (&json!(version), &json!(version - 1))
            );
            if let Some(id) = id {
                assert_eq!(hit["_id"], id);
            }
        }
        let none = json!({"query": {"term": {"name.keyword": "other"}}});
        let answer = app.done(&format!("POST {path}/_search"), none).await;
        assert_eq!(answer["hits"]["total"]["value"], 0, "{path}");
    }
}

#[rstest]
#[tokio::test]
async fn credentials_are_kept_but_never_shown(#[future(awt)] app: App) {
    app.model().await;
    let own = json!({"name": "own", "function_name": "remote", "connector": app.connector()});
    app.done(&format!("POST {MODELS}/_register"), own).await;
    for path in [CONNECTORS, MODELS, GROUPS, TASKS] {
        let all = app
            .done(
                &format!("POST {path}/_search"),
                json!({"query": {"match_all": {}}}),
            )
            .await;
        assert!(!all.to_string().contains("test-token"), "{all}");
    }
    let shown = app.seen(&format!("{CONNECTORS}/c")).await;
    assert!(shown.get("credential").is_none(), "{shown}");

    // Another process reads them from the disk, and calls the model with them.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::fs::metadata(app.data.path().join("_ml")).expect("a directory");
        assert_eq!(dir.permissions().mode() & 0o077, 0);
    }
    let app = App {
        server: serve(&app.data),
        ..app
    };
    let settings = json!({"transient": {
        "plugins.ml_commons.trusted_connector_endpoints_regex": ["http://127\\.0\\.0\\.1:.*"],
        "plugins.ml_commons.connector.private_ip_enabled": true,
    }});
    app.done("PUT /_cluster/settings", settings).await;
    let input = json!({"parameters": {"input": ["a"]}});
    app.done(&format!("POST {MODELS}/m/_predict"), input).await;
    let heard = app.heard.lock().expect("a lock").clone();
    assert_eq!(heard[0].0["authorization"], "Bearer test-token");
}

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
