//! `_plugins/_ml` (ADR 0340), with the answers of OpenSearch 3.10.1, and a model server of this process.

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use setup::{App, app, reason, serve};

mod agentic;
mod agents;
mod agents_meaning;
mod answers;
mod containers;
mod controllers;
mod embedding;
mod execute;
mod flows;
mod forests;
mod inference;
mod local;
mod mcp;
mod memory;
mod neural_stats;
mod plans;
mod ppl;
mod refusals;
mod remembering;
mod rerank;
mod retention;
mod semantic;
mod setup;
mod sparse;
mod stats;
mod stream;
mod train;
mod uploads;

const CONNECTORS: &str = "/_plugins/_ml/connectors";
const MODELS: &str = "/_plugins/_ml/models";
const GROUPS: &str = "/_plugins/_ml/model_groups";
const TASKS: &str = "/_plugins/_ml/tasks";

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
