//! Documents and questions as words with weights (ADR 0344): by the tiny models of `edgewit-encoder`, with what `PyTorch`
//! says to the same texts, and by a model server that weighs a word by how long it is.

use std::collections::BTreeMap;

use axum::{Json, Router, routing::post};
use rstest::{fixture, rstest};
use serde_json::{Map, Value, json};

use crate::{
    CONNECTORS, MODELS,
    local::{archives, node},
    setup::{App, app, reason},
};

/// Registers and deploys the archive `sparse-bert-torch` as `name`, for `function`.
async fn deployed(node: &App, name: &str, function: &str) {
    let changes = json!({
        "function_name": function, "model_format": "TORCH_SCRIPT", "model_config": null,
        "url": format!("{}/files/sparse-bert-torch.zip", node.url),
    });
    let task = node.registered(name, &changes).await;
    assert_eq!(task["state"], "COMPLETED", "{task}");
    let task = node.deployed(name).await;
    assert_eq!(task["state"], "COMPLETED", "{task}");
}

/// What `PyTorch` says to the text `at`: the text and its words.
fn expected(at: usize) -> (String, BTreeMap<String, f64>) {
    let answers = std::fs::read_to_string(archives().join("sparse.json")).expect("answers");
    let mut answers: Value = serde_json::from_str(&answers).expect("answers");
    let answer = answers["bert"][at].take();
    let words = serde_json::from_value(answer["words"].clone()).expect("words");
    (answer["text"].as_str().expect("a text").to_owned(), words)
}

fn assert_near(words: &Value, expected: &BTreeMap<String, f64>) {
    let words: BTreeMap<String, f64> = serde_json::from_value(words.clone()).expect("words");
    assert!(words.keys().eq(expected.keys()), "{words:?}");
    let is_near = |(word, weight): (&String, &f64)| (expected[word] - weight).abs() < 1e-5;
    assert!(words.iter().all(is_near), "{words:?} is not {expected:?}");
}

#[rstest]
#[tokio::test]
async fn a_model_inside_edgewit_finds_words(#[future(awt)] node: App) {
    deployed(&node, "s", "SPARSE_ENCODING").await;
    let texts = [expected(0), expected(1)];
    let body = json!({"text_docs": [texts[0].0, texts[1].0]});
    let path = "POST /_plugins/_ml/_predict/sparse_encoding/s";
    let answer = node.done(path, body).await;
    let results = answer["inference_results"].as_array().expect("results");
    assert_eq!(results.len(), 2);
    for (result, (_, words)) in results.iter().zip(&texts) {
        assert_eq!(result["output"][0]["name"], "output");
        assert_near(&result["output"][0]["dataAsMap"]["response"][0], words);
    }
}

#[rstest]
#[tokio::test]
async fn a_tokenizer_finds_the_words_of_a_question(#[future(awt)] node: App) {
    deployed(&node, "t", "SPARSE_TOKENIZE").await;
    let body = json!({"text_docs": ["overheat motor"], "parameters": {"sparse_embedding_format": "token_id"}});
    let answer = node.done(&format!("POST {MODELS}/t/_predict"), body).await;
    let words = json!({"response": [{"6": 1.0, "20": 1.0, "21": 1.0}]});
    assert_eq!(
        answer,
        json!({"inference_results": [{"output": [{"dataAsMap": words}]}]})
    );
}

fn put(pipeline: &str) -> String {
    format!("PUT /_ingest/pipeline/{pipeline}")
}

/// The ids and scores that the search `body` of `texts` finds.
async fn found(app: &App, path: &str, body: Value) -> Vec<(String, f64)> {
    let answer = app.done(path, body).await;
    let hits = answer["hits"]["hits"].as_array().expect("hits");
    let hit = |hit: &Value| Some((hit["_id"].as_str()?.to_owned(), hit["_score"].as_f64()?));
    hits.iter()
        .map(|found| hit(found).expect("an id and a score"))
        .collect()
}

/// Makes the index `texts`, whose field `w` gets the words that `model` finds in `t`, with `texts` in it.
async fn index(app: &App, model: &str, texts: &[&str]) {
    let encode = json!({"sparse_encoding": {"model_id": model, "field_map": {"t": "w"}}});
    app.done(&put("encode"), json!({"processors": [encode]}))
        .await;
    let index = json!({
        "settings": {"default_pipeline": "encode"},
        "mappings": {"properties": {"w": {"type": "rank_features"}}},
    });
    app.done("PUT /texts", index).await;
    for (id, text) in texts.iter().enumerate() {
        let request = format!("PUT /texts/_doc/{id}?refresh=true");
        let (status, answer) = app.call(&request, Some(json!({"t": text}))).await;
        assert_eq!(status, 201, "{answer}");
    }
}

/// A document gets words that are not in it, by which a question finds it. The question is only taken apart.
#[rstest]
#[tokio::test]
async fn a_question_finds_a_document_with_other_words(#[future(awt)] node: App) {
    deployed(&node, "s", "SPARSE_ENCODING").await;
    deployed(&node, "t", "SPARSE_TOKENIZE").await;
    let (text, words) = expected(2);
    assert_eq!(text, "water");
    index(&node, "s", &[&text]).await;
    let stored = node.seen("/texts/_doc/0").await;
    assert_near(&stored["_source"]["w"], &words);
    let (word, weight) = words
        .iter()
        .find(|(word, _)| *word != "water" && !word.starts_with('#'))
        .expect("another word");
    let query = json!({"query": {"neural_sparse": {"w": {"query_text": word, "model_id": "t"}}}});
    let found = found(&node, "POST /texts/_search", query).await;
    let [(_, score)] = found.as_slice() else {
        panic!("{found:?}");
    };
    // The index keeps a weight a little less exactly.
    assert!((score - weight).abs() < 0.005 * weight, "{score}, {weight}");
}

/// Weighs each word of a text by how long it is.
async fn weigh(Json(body): Json<Value>) -> Json<Value> {
    let texts = body["input"].as_array().cloned().unwrap_or_default();
    let words = texts.iter().map(|text| {
        let words = text.as_str().unwrap_or_default().split(' ');
        let words = words.map(|word| (word.to_owned(), json!(word.len())));
        words.collect::<Map<_, _>>()
    });
    Json(words.collect())
}

/// Makes the connector `id` to a server that finds words.
pub async fn weighing(app: &App, id: &str) {
    let server = Router::new().route("/words", post(weigh));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!(
        "http://{}/words",
        listener.local_addr().expect("an address")
    );
    tokio::spawn(async move { axum::serve(listener, server).await });
    let mut connector = app.connector();
    connector["connector_id"] = json!(id);
    connector["actions"][0]["url"] = json!(url);
    let action = connector["actions"][0].as_object_mut().expect("an action");
    action.remove("post_process_function");
    app.done(&format!("POST {CONNECTORS}/_create"), connector)
        .await;
}

/// A node with the model `m`, which asks a server for words.
#[fixture]
async fn remote(#[future(awt)] app: App) -> App {
    weighing(&app, "c").await;
    let model =
        json!({"name": "m", "model_id": "m", "function_name": "remote", "connector_id": "c"});
    app.done(&format!("POST {MODELS}/_register"), model).await;
    app
}

#[rstest]
#[tokio::test]
async fn a_model_server_finds_words_for_documents_and_questions(#[future(awt)] remote: App) {
    index(&remote, "m", &["the smoke", "smoke alarm", "a lamp"]).await;
    let stored = remote.seen("/texts/_doc/1").await;
    assert_eq!(stored["_source"]["w"], json!({"smoke": 5.0, "alarm": 5.0}));
    let query =
        json!({"query": {"neural_sparse": {"w": {"query_text": "alarm the", "model_id": "m"}}}});
    let found = found(&remote, "POST /texts/_search", query).await;
    assert_eq!(found, [("1".to_owned(), 25.0), ("0".to_owned(), 9.0)]);
}

/// Of the words with 5 and 3 letters, the second finds no documents, but adds to those that the first finds.
#[rstest]
#[tokio::test]
async fn a_search_in_two_phases_scores_the_best_hits_by_all_words(#[future(awt)] remote: App) {
    index(&remote, "m", &["the smoke", "the", "smoke"]).await;
    let two = json!({"request_processors": [{"neural_sparse_two_phase_processor": {
        "two_phase_parameter": {"prune_ratio": 0.7},
    }}]});
    remote.done("PUT /_search/pipeline/two", two).await;
    let query =
        json!({"query": {"neural_sparse": {"w": {"query_text": "smoke the", "model_id": "m"}}}});
    let all = found(&remote, "POST /texts/_search", query.clone()).await;
    let ids = |found: &[(String, f64)]| found.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&all), ["0", "2", "1"]);
    let path = "POST /texts/_search?search_pipeline=two";
    assert_eq!(found(&remote, path, query).await, all[..2]);
}

#[rstest]
#[tokio::test]
async fn a_model_that_finds_no_words_fails_the_search_and_the_write(#[future(awt)] app: App) {
    app.model().await;
    let encode = json!({"sparse_encoding": {"model_id": "m", "field_map": {"t": "w"}}});
    app.done(&put("encode"), json!({"processors": [encode]}))
        .await;
    let why = "The inference result can not be null or empty.";
    let write = app
        .call("PUT /x/_doc/1?pipeline=encode", Some(json!({"t": "a"})))
        .await;
    assert_eq!((write.0, reason(&write.1)), (400, why));
    let query = json!({"query": {"neural_sparse": {"w": {"query_text": "a", "model_id": "m"}}}});
    let search = app.call("POST /_search", Some(query)).await;
    assert_eq!((search.0, reason(&search.1)), (400, why));
}

/// The fields of one document get words or the numbers of tokens, as their types want, and so do the questions to them.
#[rstest]
#[tokio::test]
async fn a_sparse_vector_gets_the_numbers_of_tokens(#[future(awt)] node: App) {
    deployed(&node, "s", "SPARSE_ENCODING").await;
    deployed(&node, "t", "SPARSE_TOKENIZE").await;
    let counts = json!({"persistent": {"plugins.neural_search.stats_enabled": true}});
    node.done("PUT /_cluster/settings", counts).await;
    let (text, words) = expected(2);
    let encode = json!({"sparse_encoding": {"model_id": "s", "field_map": {"t": "v", "u": "w"}}});
    node.done(&put("encode"), json!({"processors": [encode]}))
        .await;
    let fields = json!({"w": {"type": "rank_features"},
        "v": {"type": "sparse_vector", "method": {"name": "seismic"}}});
    let index =
        json!({"settings": {"default_pipeline": "encode"}, "mappings": {"properties": fields}});
    node.done("PUT /texts", index).await;
    let document = json!({"t": text, "u": text});
    let (status, answer) = node
        .call("PUT /texts/_doc/0?refresh=true", Some(document))
        .await;
    assert_eq!(status, 201, "{answer}");
    let stored = node.seen("/texts/_doc/0").await;
    assert_near(&stored["_source"]["w"], &words);
    let numbers = stored["_source"]["v"].as_object().expect("an object");
    assert_eq!(numbers.len(), words.len());
    assert!(numbers.keys().all(|token| token.parse::<u32>().is_ok()));
    let asked = |field: &str| json!({"query": {"neural_sparse": {field: {"query_text": text, "model_id": "t"}}}});
    let by_number = found(&node, "POST /texts/_search", asked("v")).await;
    assert_eq!(by_number.len(), 1);
    assert_eq!(
        found(&node, "POST /texts/_search", asked("w")).await,
        by_number
    );
    let stats = node.seen("/_plugins/_neural/stats").await;
    let counted = &stats["all_nodes"];
    assert_eq!(
        [
            &counted["processors"]["ingest"]["sparse_encoding_seismic_executions"],
            &counted["query"]["neural_sparse"]["seismic_query_requests"],
        ],
        [1, 1]
    );
}
