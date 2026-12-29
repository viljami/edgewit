//! Connectors and models in a cluster (ADR 0340): any node takes a change, and every node knows and calls the model.

use axum::{Json, Router, routing::post};
use http::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use super::Cluster;

#[tokio::test(flavor = "multi_thread")]
async fn a_model_registered_on_one_node_is_called_on_all() {
    let cluster = Cluster::start().await;
    let follower = cluster.follower().await;
    let settings = json!({"persistent": {
        "plugins.ml_commons.trusted_connector_endpoints_regex": ["http://127\\.0\\.0\\.1:1/.*"],
        "plugins.ml_commons.connector.private_ip_enabled": true,
    }})
    .to_string();
    let (status, answer) = cluster
        .call(follower, Method::PUT, "/_cluster/settings", Some(&settings))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let model = json!({"name": "m", "model_id": "m", "function_name": "remote", "connector": {
        "name": "c", "version": "1", "protocol": "http", "credential": {"key": "test-token"},
        "actions": [{"action_type": "predict", "method": "POST", "url": "http://127.0.0.1:1/",
            "request_body": "{}"}],
    }})
    .to_string();
    let path = "/_plugins/_ml/models/_register";
    let (status, answer) = cluster
        .call(follower, Method::POST, path, Some(&model))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let one = "/_plugins/_ml/models/m";
    for at in 0..cluster.nodes.len() {
        cluster.wait(at, one, |found| found["name"] == "m").await;
        let predict = format!("{one}/_predict");
        let (status, answer) = cluster.call(at, Method::POST, &predict, Some("{}")).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{answer}");
        assert!(
            answer.to_string().contains("Connect to 127.0.0.1:1 failed"),
            "{answer}"
        );
    }
    every_node_counts(&cluster).await;
    let (status, _) = cluster.call(follower, Method::DELETE, one, None).await;
    assert_eq!(status, StatusCode::OK);
}

/// Each node called the model once, in vain; whichever is asked, all of them answer.
async fn every_node_counts(cluster: &Cluster) {
    let all = cluster.nodes.len();
    let deploy = "/_plugins/_ml/models/m/_deploy";
    let (status, answer) = cluster.call(0, Method::POST, deploy, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let profile = "/_plugins/_ml/profile/models/m";
    for at in 0..all {
        let is_known = |shown: &Value| {
            let nodes = shown["nodes"].as_object();
            nodes.is_some_and(|nodes| nodes.len() == all)
        };
        cluster.wait(at, profile, is_known).await;
        let by_model = cluster.get(at, &format!("{profile}?view=model")).await;
        let nodes = by_model["models"]["m"]["nodes"].as_object();
        assert_eq!(nodes.map(serde_json::Map::len), Some(all), "{by_model}");

        let shown = cluster.get(at, "/_plugins/_ml/stats").await;
        assert_eq!(shown["ml_model_count"], 1, "{shown}");
        assert_eq!(shown.get("_nodes"), None);
        let nodes = shown["nodes"].as_object().expect("nodes");
        assert_eq!(nodes.len(), all, "{shown}");
        for node in nodes.values() {
            let calls = &node["models"]["m"]["predict"];
            assert_eq!(
                calls,
                &json!({"ml_action_request_count": 1, "ml_action_failure_count": 1}),
                "{shown}"
            );
        }
        let id = nodes.keys().next().expect("a node");
        let path = format!("/_plugins/_ml/{id}/stats/ml_failure_count");
        let one = cluster.get(at, &path);
        let one = one.await;
        let named = one["nodes"].as_object().expect("nodes").keys();
        assert_eq!(named.collect::<Vec<_>>(), [id], "{one}");
        // A body says which nodes are asked, and the path does not matter then.
        let body = json!({"target_stat_levels": ["model"], "node_ids": [id]}).to_string();
        let path = "/_plugins/_ml/nope/stats";
        let (_, one) = cluster.call(at, Method::GET, path, Some(&body)).await;
        let named = one["nodes"].as_object().expect("nodes").keys();
        assert_eq!(named.collect::<Vec<_>>(), [id], "{one}");
        let none = cluster.get(at, path).await;
        assert_eq!(none.get("nodes"), None, "{none}");
        assert_eq!(none["ml_model_count"], 1, "{none}");
    }
    let undeploy = "/_plugins/_ml/models/m/_undeploy";
    let (status, answer) = cluster.call(0, Method::POST, undeploy, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

/// Embeds each text as its length.
async fn embeddings(Json(body): Json<Value>) -> Json<Value> {
    let texts = body["input"].as_array().cloned().unwrap_or_default();
    let length = |text: &Value| json!([text.as_str().map_or(0, str::len), 0.5]);
    let data = texts.iter().map(|text| json!({"embedding": length(text)}));
    Json(json!({"data": data.collect::<Vec<Value>>()}))
}

/// Whichever node is asked, the pipeline has the model called there, and so has the query.
#[tokio::test(flavor = "multi_thread")]
async fn documents_are_embedded_and_found_on_every_node() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("an address").port();
    let models = Router::new().route("/", post(embeddings));
    tokio::spawn(async move { axum::serve(listener, models).await });
    let cluster = Cluster::start().await;
    let done = async |at, method, path: &str, body: String| {
        let (status, answer) = cluster.call(at, method, path, Some(&body)).await;
        assert!(status.is_success(), "{path}: {answer}");
        answer
    };
    let first = cluster.node("c1");
    let settings = json!({"persistent": {
        "plugins.ml_commons.trusted_connector_endpoints_regex": ["http://127\\.0\\.0\\.1:.*"],
        "plugins.ml_commons.connector.private_ip_enabled": true,
    }});
    let action = json!({
        "action_type": "predict", "method": "POST", "url": format!("http://127.0.0.1:{port}/"),
        "request_body": "{\"input\": ${parameters.input}}",
        "pre_process_function": "connector.pre_process.openai.embedding",
        "post_process_function": "connector.post_process.openai.embedding",
    });
    let model = json!({"name": "m", "model_id": "m", "function_name": "remote", "connector": {
        "name": "c", "version": "1", "protocol": "http", "credential": {"key": "test-token"}, "actions": [action],
    }});
    let embed = json!({"text_embedding": {"model_id": "m", "field_map": {"t": "v"}}});
    let index = json!({
        "settings": {"number_of_shards": 3, "number_of_replicas": 1, "index.knn": true, "default_pipeline": "embed"},
        "mappings": {"properties": {"v": {"type": "knn_vector", "dimension": 2}}},
    });
    for (method, path, body) in [
        (Method::PUT, "/_cluster/settings", settings),
        (Method::POST, "/_plugins/_ml/models/_register", model),
        (
            Method::PUT,
            "/_ingest/pipeline/embed",
            json!({"processors": [embed]}),
        ),
        (Method::PUT, "/texts", index),
    ] {
        done(first, method, path, body.to_string()).await;
    }
    cluster
        .wait(first, "/_cluster/health", |health| {
            health["status"] == "green"
        })
        .await;
    let nodes = 0..cluster.nodes.len();
    for at in nodes.clone() {
        cluster
            .wait(at, "/_plugins/_ml/models/m", |found| found["name"] == "m")
            .await;
        cluster
            .wait(at, "/_ingest/pipeline/embed", |found| {
                found.get("embed").is_some()
            })
            .await;
        // Each node writes texts that no other does.
        let text = |n: usize| "x".repeat(1 + 10 * at + n);
        let lines = (0..4).map(|n| {
            format!(
                "{{\"index\":{{\"_id\":\"{at}-{n}\"}}}}\n{}\n",
                json!({"t": text(n)})
            )
        });
        let answer = done(
            at,
            Method::POST,
            "/texts/_bulk?refresh=true",
            lines.collect(),
        )
        .await;
        assert_eq!(answer["errors"], false, "{answer}");
        let one = format!("/texts/_doc/{at}-4?refresh=true");
        done(at, Method::PUT, &one, json!({"t": text(4)}).to_string()).await;
    }
    for at in nodes.clone() {
        for written in nodes.clone() {
            for n in 0..5 {
                let text = "x".repeat(1 + 10 * written + n);
                let query = json!({"neural": {"v": {"query_text": text, "model_id": "m", "k": 1}}});
                let search = json!({"size": 1, "query": query}).to_string();
                let answer = done(at, Method::POST, "/texts/_search", search).await;
                assert_eq!(
                    answer["hits"]["hits"][0]["_id"],
                    format!("{written}-{n}"),
                    "{answer}"
                );
            }
        }
    }
}

/// Each node fetches its own copy of a model that runs inside Edgewit, and says the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_inside_edgewit_runs_on_every_node() {
    let archives = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../edgewit-encoder/tests/files"
    );
    let vars = [
        ("EDGEWIT_ML__MODEL_MEMORY_MB", "1"),
        ("EDGEWIT_ML__MODEL_PATH", archives),
    ];
    let vars = vars.map(|(name, value)| (name.to_owned(), value.to_owned()));
    let cluster = Cluster::start_with(|_| vars.to_vec()).await;
    let follower = cluster.follower().await;
    let done = async |at, method, path: &str, body: Value| {
        let (status, answer) = cluster
            .call(at, method, path, Some(&body.to_string()))
            .await;
        assert!(status.is_success(), "{path}: {answer}");
        answer
    };
    let settings = json!({"persistent": {
        "plugins.ml_commons.allow_registering_model_via_url": true,
        "plugins.ml_commons.trusted_url_regex": "^file://",
    }});
    done(follower, Method::PUT, "/_cluster/settings", settings).await;
    let model = json!({"name": "m", "model_id": "m", "version": "1", "model_format": "ONNX",
        "url": format!("file://{archives}/bert-onnx.zip"),
        "model_config": {"model_type": "bert", "embedding_dimension": 8, "framework_type": "huggingface_transformers"}});
    let register = "/_plugins/_ml/models/_register?deploy=true";
    done(follower, Method::POST, register, model).await;
    let one = "/_plugins/_ml/models/m";
    let mut vectors = Vec::new();
    for at in 0..cluster.nodes.len() {
        cluster
            .wait(at, one, |found| found["model_state"] == "DEPLOYED")
            .await;
        let texts = json!({"text_docs": ["motor too hot"]});
        let answer = done(at, Method::POST, &format!("{one}/_predict"), texts).await;
        vectors.push(answer["inference_results"][0]["output"][0]["data"].clone());
        let files = cluster.nodes[at].data_dir.join("_ml/models");
        assert_eq!(files.read_dir().expect("files").count(), 1);
    }
    assert_eq!(vectors[0].as_array().map(Vec::len), Some(8));
    assert!(vectors.iter().all(|vector| *vector == vectors[0]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_trained_through_one_node_answers_on_all() {
    let cluster = Cluster::start().await;
    let follower = cluster.follower().await;
    let documents =
        "{\"index\":{}}\n{\"a\":1.5}\n{\"index\":{}}\n{\"a\":1.6}\n{\"index\":{}}\n{\"a\":90.5}\n";
    let bulk = "/rows/_bulk?refresh=true";
    let (status, answer) = cluster
        .call(follower, Method::POST, bulk, Some(documents))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let body = json!({"parameters": {"centroids": 2}, "input_index": ["rows"],
        "input_query": {"_source": ["a"], "sort": ["a"]}})
    .to_string();
    let train = "/_plugins/_ml/_train/kmeans";
    let (status, trained) = cluster
        .call(follower, Method::POST, train, Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{trained}");
    let id = trained["model_id"].as_str().expect("an id");
    let one = format!("/_plugins/_ml/models/{id}");
    let mut answers = Vec::new();
    for at in 0..cluster.nodes.len() {
        cluster
            .wait(at, &one, |found| found["model_state"] == "TRAINED")
            .await;
        let predict = format!("{one}/_predict");
        let (status, said) = cluster.call(at, Method::POST, &predict, Some(&body)).await;
        assert_eq!(status, StatusCode::OK, "{said}");
        let group = |row: &Value| row["values"][0]["value"].clone();
        let rows = said["prediction_result"]["rows"].as_array().expect("rows");
        answers.push(rows.iter().map(group).collect::<Vec<_>>());
    }
    assert_eq!(
        answers,
        vec![vec![json!(0), json!(0), json!(1)]; cluster.nodes.len()]
    );
    let later = format!("{train}?async=true");
    let (status, begun) = cluster
        .call(follower, Method::POST, &later, Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{begun}");
    let task = format!(
        "/_plugins/_ml/tasks/{}",
        begun["task_id"].as_str().expect("an id")
    );
    let done = |task: &Value| task["state"] == "COMPLETED";
    let task = cluster.wait(follower, &task, done).await;
    assert!(task["model_id"].is_string(), "{task}");
}
