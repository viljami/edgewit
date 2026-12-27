//! Models that run inside Edgewit (ADR 0342): the tiny ones of `edgewit-encoder`, with what `PyTorch` says to the same
//! texts.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use axum::{Router, body::Bytes, extract::State, http::StatusCode, http::Uri};
use edgewit::config::ml::Ml;
use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::{
    MODELS, TASKS,
    setup::{App, Heard, reason, serve_with},
};

/// The hash of a model that nobody has.
const OTHER: &str = "0000000000000000000000000000000000000000000000000000000000000000";

pub fn archives() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../edgewit-encoder/tests/files")
}

/// An archive at `/files/<name>`, and a repository of pretrained models, which has one.
async fn models(State(files): State<PathBuf>, path: Uri) -> Result<Bytes, StatusCode> {
    let place = "/huggingface/tiny/bert/1.0/onnx/";
    let path = path.path();
    let name = path.strip_prefix("/files/").or_else(|| {
        let name = path.strip_prefix(place)?;
        Some(if name == "tiny_bert-1.0-onnx.zip" {
            "bert-onnx.zip"
        } else {
            name
        })
    });
    if name == Some("config.json") {
        let said = json!({"function_name": "TEXT_EMBEDDING", "model_config": vectors()});
        return Ok(said.to_string().into());
    }
    let read = name.and_then(|name| std::fs::read(files.join(name)).ok());
    read.map(Bytes::from).ok_or(StatusCode::NOT_FOUND)
}

fn config(url: &str) -> Ml {
    Ml {
        model_memory_mb: 1,
        model_path: Some(archives()),
        model_repository: url.to_owned(),
        ..Ml::default()
    }
}

fn vectors() -> Value {
    json!({"model_type": "bert", "embedding_dimension": 8, "framework_type": "sentence_transformers"})
}

/// A node that may run models in one MiB.
#[fixture]
pub async fn node() -> App {
    let models = Router::new().fallback(models).with_state(archives());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("an address"));
    tokio::spawn(async move { axum::serve(listener, models).await });
    let data = tempfile::tempdir().expect("a directory");
    let app = App {
        server: serve_with(&data, &config(&url)),
        data,
        url,
        heard: Heard::default(),
    };
    let settings = json!({"persistent": {
        "plugins.ml_commons.allow_registering_model_via_url": true,
        "plugins.ml_commons.trusted_url_regex": "^(http|file)://",
        "plugins.ml_commons.connector.private_ip_enabled": true,
    }});
    app.done("PUT /_cluster/settings", settings).await;
    app
}

impl App {
    /// A request to register the archive `name`, with `changes`.
    fn wanted(&self, name: &str, changes: &Value) -> Value {
        let mut wanted = json!({"name": name, "model_id": name, "version": "1", "model_format": "ONNX",
            "model_config": vectors(), "url": format!("{}/files/{name}.zip", self.url)});
        for (key, value) in changes.as_object().expect("changes") {
            wanted[key] = value.clone();
        }
        wanted
    }

    /// The task that `answer` names, when it is over.
    pub async fn over(&self, answer: &Value) -> Value {
        assert_eq!(answer["status"], "CREATED", "{answer}");
        let id = answer["task_id"].as_str().expect("a task");
        for _ in 0..500 {
            let task = self.seen(&format!("{TASKS}/{id}")).await;
            if task["state"] != "CREATED" {
                return task;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("{answer} takes too long");
    }

    pub async fn registered(&self, name: &str, changes: &Value) -> Value {
        let wanted = self.wanted(name, changes);
        self.over(&self.done(&format!("POST {MODELS}/_register"), wanted).await)
            .await
    }

    pub async fn deployed(&self, name: &str) -> Value {
        let (status, answer) = self
            .call(&format!("POST {MODELS}/{name}/_deploy"), None)
            .await;
        assert_eq!(
            (status, &answer["task_type"]),
            (200, &json!("DEPLOY_MODEL")),
            "{answer}"
        );
        self.over(&answer).await
    }

    /// The vectors of `texts`.
    async fn vectors(&self, name: &str, texts: &[&str]) -> Vec<Value> {
        let answer = self
            .done(
                &format!("POST {MODELS}/{name}/_predict"),
                json!({"text_docs": texts}),
            )
            .await;
        let results = answer["inference_results"].as_array().expect("results");
        results
            .iter()
            .map(|result| result["output"][0]["data"].clone())
            .collect()
    }
}

/// What `PyTorch` says to the text `at` of the model `bert`: the text and its vector.
fn expected(at: usize) -> (String, Vec<f64>) {
    let answers = std::fs::read_to_string(archives().join("answers.json")).expect("answers");
    let mut answers: Value = serde_json::from_str(&answers).expect("answers");
    let answer = answers["bert"][at].take();
    let vector = serde_json::from_value(answer["mean"].clone()).expect("a vector");
    (answer["text"].as_str().expect("a text").to_owned(), vector)
}

fn assert_near(vector: &Value, expected: &[f64]) {
    let vector: Vec<f64> = serde_json::from_value(vector.clone()).expect("a vector");
    assert_eq!(vector.len(), expected.len());
    let is_near = vector
        .iter()
        .zip(expected)
        .all(|(one, other)| (one - other).abs() < 1e-5);
    assert!(is_near, "{vector:?} is not {expected:?}");
}

#[rstest]
#[tokio::test]
async fn a_model_is_fetched_deployed_called_and_removed(#[future(awt)] node: App) {
    let task = node.registered("bert-onnx", &json!({})).await;
    assert_eq!(
        (&task["state"], &task["model_id"], &task["task_type"]),
        (
            &json!("COMPLETED"),
            &json!("bert-onnx"),
            &json!("REGISTER_MODEL")
        )
    );
    let one = format!("{MODELS}/bert-onnx");
    let shown = node.seen(&one).await;
    let size = std::fs::metadata(archives().join("bert-onnx.zip"))
        .expect("a file")
        .len();
    assert_eq!(
        (&shown["model_state"], &shown["model_content_size_in_bytes"]),
        (&json!("REGISTERED"), &json!(size))
    );
    let hash = shown["model_content_hash_value"].as_str().expect("a hash");
    let files = node.data.path().join("_ml/models").join(hash);
    assert!(files.join("model.onnx").exists() || files.read_dir().expect("files").count() > 0);

    let early = node
        .call(
            &format!("POST {one}/_predict"),
            Some(json!({"text_docs": ["a"]})),
        )
        .await;
    assert_eq!(
        (early.0, reason(&early.1)),
        (400, "Model not ready yet. Please deploy the model first.")
    );

    assert_eq!(node.deployed("bert-onnx").await["state"], "COMPLETED");
    assert_eq!(node.seen(&one).await["model_state"], "DEPLOYED");
    let texts = [expected(0), expected(1), expected(2)];
    let found = node
        .vectors(
            "bert-onnx",
            &texts.each_ref().map(|(text, _)| text.as_str()),
        )
        .await;
    for (found, (_, expected)) in found.iter().zip(&texts) {
        assert_near(found, expected);
    }

    let (status, answer) = node.call(&format!("DELETE {one}"), None).await;
    assert_eq!(status, 400, "a deployed model stays: {answer}");
    let (status, answer) = node.call(&format!("POST {one}/_undeploy"), None).await;
    assert_eq!(status, 200, "{answer}");
    let (status, answer) = node.call(&format!("DELETE {one}"), None).await;
    assert_eq!(status, 200, "{answer}");
    for _ in 0..500 {
        if !files.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("its files are still there");
}

/// The other places that a model comes from.
#[rstest]
#[case::a_file(json!({"url": format!("file://{}/bert-onnx.zip", archives().display())}))]
#[case::the_repository(json!({"name": "huggingface/tiny/bert", "version": "1.0", "url": null, "model_config": null}))]
#[tokio::test]
async fn a_model_can_come_from_elsewhere(#[future(awt)] node: App, #[case] from: Value) {
    let settings = json!({"persistent": {"plugins.ml_commons.connector.private_ip_enabled": null}});
    node.done("PUT /_cluster/settings", settings).await;
    let wanted = node.wanted("m", &from);
    let answer = node
        .done(&format!("POST {MODELS}/_register?deploy=true"), wanted)
        .await;
    let task = node.over(&answer).await;
    assert_eq!(task["state"], "COMPLETED", "{task}");
    let mut state = Value::Null;
    for _ in 0..500 {
        state = node.seen(&format!("{MODELS}/m")).await["model_state"].take();
        if state == "DEPLOYED" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(state, "DEPLOYED");
    let (text, vector) = expected(0);
    assert_near(&node.vectors("m", &[&text]).await[0], &vector);
}

#[rstest]
#[case::changed(json!({"model_content_hash_value": OTHER}), "model content changed")]
#[case::missing(json!({"url": "[url]/files/x.zip"}), "The model cannot be fetched: [url]/files/x.zip answered 404 Not Found")]
#[case::no_archive(json!({"url": "[url]/files/answers.json"}), "The model cannot be used: it is no ZIP archive")]
#[case::unknown(json!({"name": "a", "url": null}), "The model cannot be fetched: [url]/a/1/onnx/config.json answered 404 Not Found")]
#[tokio::test]
async fn a_task_says_why_a_model_could_not_be_registered(
    #[future(awt)] node: App,
    #[case] mut changes: Value,
    #[case] why: &str,
) {
    if let Some(url) = changes["url"].as_str() {
        changes["url"] = json!(url.replace("[url]", &node.url));
    } else if changes.get("url") != Some(&Value::Null) {
        changes.as_object_mut().expect("changes").remove("url");
    }
    let task = node.registered("bert-onnx", &changes).await;
    let error = task["error"]
        .as_str()
        .unwrap_or_default()
        .replace(&node.url, "[url]");
    assert_eq!(task["state"], "FAILED", "{task}");
    assert!(error.starts_with(why), "{error}");
    let (status, _) = node.call(&format!("GET {MODELS}/bert-onnx"), None).await;
    assert_eq!(status, 404, "it left no model");
}

/// What is refused before a task is made: the `setting` that the request needs is off.
#[rstest]
#[case::by_url(
    "allow_registering_model_via_url",
    "To upload custom model user needs to enable allow_registering_model_via_url settings. Otherwise please use \
     OpenSearch pre-trained models."
)]
#[case::by_address("trusted_url_regex", "URL can't match trusted url regex")]
#[tokio::test]
async fn an_address_has_to_be_allowed(
    #[future(awt)] node: App,
    #[case] setting: &str,
    #[case] why: &str,
) {
    let off = if setting == "trusted_url_regex" {
        json!("^https://")
    } else {
        Value::Null
    };
    let settings = json!({"persistent": {format!("plugins.ml_commons.{setting}"): off}});
    node.done("PUT /_cluster/settings", settings).await;
    let wanted = node.wanted("bert-onnx", &json!({}));
    let (status, answer) = node
        .call(&format!("POST {MODELS}/_register"), Some(wanted))
        .await;
    assert_eq!((status, reason(&answer)), (400, why));
}

#[rstest]
#[tokio::test]
async fn a_node_without_memory_for_models_runs_none(#[future(awt)] node: App) {
    node.registered("bert-onnx", &json!({})).await;
    let node = App {
        server: serve_with(&node.data, &Ml::default()),
        ..node
    };
    let wanted = node.wanted("other", &json!({}));
    for (request, body) in [("_register", Some(wanted)), ("bert-onnx/_deploy", None)] {
        let (status, answer) = node.call(&format!("POST {MODELS}/{request}"), body).await;
        assert_eq!(status, 400, "{answer}");
        assert!(
            reason(&answer).contains("set [ml.model_memory_mb]"),
            "{answer}"
        );
    }
}

/// `most` models of the same size fit; the next one does not, until one of them is undeployed.
#[rstest]
#[tokio::test]
async fn models_share_their_memory(#[future(awt)] node: App) {
    let url = json!({"url": format!("{}/files/roberta-torch.zip", node.url), "model_format": "TORCH_SCRIPT"});
    let mut fit = Vec::new();
    let refused = loop {
        let name = format!("m{}", fit.len());
        assert_eq!(node.registered(&name, &url).await["state"], "COMPLETED");
        let task = node.deployed(&name).await;
        if task["state"] != "COMPLETED" {
            break (name, task);
        }
        fit.push(name);
        assert!(fit.len() < 200, "there is no limit");
    };
    let (name, task) = refused;
    let error = task["error"].as_str().unwrap_or_default();
    assert!(
        fit.len() > 1 && error.contains("raise [ml.model_memory_mb]"),
        "{task}"
    );
    let one = format!("{MODELS}/{name}");
    assert_eq!(node.seen(&one).await["model_state"], "DEPLOY_FAILED");
    let (status, _) = node
        .call(&format!("POST {MODELS}/m0/_undeploy"), None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(node.deployed(&name).await["state"], "COMPLETED");
}

/// Documents and questions get their vectors from the same model, also after a restart, and with its files gone.
#[rstest]
#[tokio::test]
async fn a_model_embeds_documents_and_questions(#[future(awt)] node: App) {
    node.registered("bert-onnx", &json!({})).await;
    node.deployed("bert-onnx").await;
    let embed = json!({"text_embedding": {"model_id": "bert-onnx", "field_map": {"t": "v"}}});
    node.done(
        "PUT /_ingest/pipeline/embed",
        json!({"processors": [embed]}),
    )
    .await;
    let index = json!({
        "settings": {"index.knn": true, "default_pipeline": "embed"},
        "mappings": {"properties": {"v": {"type": "knn_vector", "dimension": 8, "space_type": "l2"}}},
    });
    node.done("PUT /texts", index).await;
    let texts = [expected(0), expected(1), expected(2)];
    for (id, (text, _)) in texts.iter().enumerate() {
        let (status, answer) = node
            .call(
                &format!("PUT /texts/_doc/{id}?refresh=true"),
                Some(json!({"t": text})),
            )
            .await;
        assert_eq!(status, 201, "{answer}");
    }
    let stored = node.seen("/texts/_doc/1").await;
    assert_near(&stored["_source"]["v"], &texts[1].1);

    let query = json!({"query": {"neural": {"v": {"query_text": texts[1].0, "model_id": "bert-onnx", "k": 1}}}});
    let found = node.done("POST /texts/_search", query.clone()).await;
    assert_eq!(found["hits"]["hits"][0]["_id"], "1");

    let App {
        server,
        data,
        url,
        heard,
    } = node;
    drop(server);
    std::fs::remove_dir_all(data.path().join("_ml/models")).expect("its files");
    let node = App {
        server: serve_with(&data, &config(&url)),
        data,
        url,
        heard,
    };
    let found = node.done("POST /texts/_search", query).await;
    assert_eq!(found["hits"]["hits"][0]["_id"], "1");
}

/// A model that was trained with a word before each text gets it.
#[rstest]
#[tokio::test]
async fn questions_and_documents_can_differ(#[future(awt)] node: App) {
    let mut config = vectors();
    config["query_prefix"] = json!("hot ");
    config["passage_prefix"] = json!("");
    node.registered("bert-onnx", &json!({"model_config": config}))
        .await;
    node.registered(
        "plain",
        &json!({"url": format!("{}/files/bert-onnx.zip", node.url)}),
    )
    .await;
    for name in ["bert-onnx", "plain"] {
        node.deployed(name).await;
    }
    let asked = async |kind: &str| {
        let body = json!({"text_docs": ["motor"], "parameters": {"content_type": kind}});
        let answer = node
            .done(&format!("POST {MODELS}/bert-onnx/_predict"), body)
            .await;
        answer["inference_results"][0]["output"][0]["data"].clone()
    };
    let plain = node.vectors("plain", &["hot motor", "motor"]).await;
    assert_eq!([asked("query").await, asked("passage").await], plain[..]);
    let body = json!({"text_docs": ["motor"]});
    let (status, answer) = node
        .call(&format!("POST {MODELS}/bert-onnx/_predict"), Some(body))
        .await;
    assert_eq!(status, 400, "it has to be said which: {answer}");
}

/// The model that ranks has what `PyTorch` says to the same texts as its scores.
#[rstest]
#[tokio::test]
async fn a_model_ranks_the_hits_of_a_search(#[future(awt)] node: App) {
    let ranker = json!({
        "function_name": "TEXT_SIMILARITY",
        "model_config": {"model_type": "bert", "framework_type": "huggingface_transformers"},
    });
    node.registered("ranker-bert-onnx", &ranker).await;
    node.deployed("ranker-bert-onnx").await;
    let answers = std::fs::read_to_string(archives().join("rankers.json")).expect("answers");
    let answers: Value = serde_json::from_str(&answers).expect("answers");
    let question = &answers["bert"][0]["pair"][0];
    let score = |at: usize| answers["bert"][at]["scores"][0].as_f64().expect("a score");
    let texts = [0, 1].map(|at| answers["bert"][at]["pair"][1].clone());
    for (id, text) in texts.iter().enumerate() {
        let request = format!("PUT /texts/_doc/{id}?refresh=true");
        node.call(&request, Some(json!({"t": text}))).await;
    }
    let rerank = json!({
        "ml_opensearch": {"model_id": "ranker-bert-onnx"}, "context": {"document_fields": ["t"]},
    });
    let search = json!({
        "sort": [{"t.keyword": "desc"}],
        "search_pipeline": {"response_processors": [{"rerank": rerank}]},
        "ext": {"rerank": {"query_context": {"query_text": question}}},
    });
    let answer = node.done("POST /texts/_search", search).await;
    let hits = [0, 1].map(|at| &answer["hits"]["hits"][at]);
    assert_eq!(hits.map(|hit| &hit["_id"]), ["0", "1"], "{answer}");
    let scores = json!(hits.map(|hit| &hit["_score"]));
    assert_near(&scores, &[score(0), score(1)]);

    let body = json!({"query_text": question, "text_docs": texts});
    let request = "POST /_plugins/_ml/_predict/text_similarity/ranker-bert-onnx";
    let said = node.done(request, body).await;
    let said = [0, 1].map(|at| &said["inference_results"][at]["output"][0]["data"][0]);
    assert_near(&json!(said), &[score(0), score(1)]);

    let embed = json!({"text_docs": ["motor"]});
    let request = "POST /_plugins/_ml/_predict/text_embedding/ranker-bert-onnx";
    let (status, answer) = node.call(request, Some(embed)).await;
    let expected = "The model runs [text_similarity], not [text_embedding]";
    assert_eq!((status, reason(&answer)), (400, expected));
}
