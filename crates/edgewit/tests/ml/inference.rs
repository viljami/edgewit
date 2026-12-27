//! `ml_inference` in the pipelines of a node (ADR 0345).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::setup::{App, app, reason};

/// `ml_inference` with the model that says under `got` what it was told.
fn infer(options: &Value) -> Value {
    let mut all = json!({"model_id": "echo"});
    let options = options.as_object().expect("options").clone();
    all.as_object_mut().expect("options").extend(options);
    json!({"ml_inference": all})
}

/// The index `notes`, whose documents get the model's answer and the vector `v` of a text as long as it, and the
/// pipeline `both`, which looks for `dog` whatever is asked, and tells the model about the hits.
#[fixture]
async fn notes(#[future(awt)] app: App) -> App {
    let mut echo = app.connector();
    echo["actions"][0] = json!({
        "action_type": "predict", "method": "POST", "url": app.url.replace("/embeddings", "/echo"), "headers": {},
        "request_body": "{\"i\": \"${parameters.i}\", \"to\": \"${parameters.to:-}\"}",
    });
    app.model_of("echo", ("e", echo)).await;
    app.model().await;
    let says = infer(&json!({
        "input_map": [{"i": "t"}], "output_map": [{"said": "got.i"}], "model_config": {"to": "x"},
    }));
    let embeds = json!({"text_embedding": {"model_id": "m", "field_map": {"t": "v"}}});
    app.done(
        "PUT /_ingest/pipeline/says",
        json!({"processors": [says, embeds]}),
    )
    .await;
    let word = "query.match.t.query";
    let before = infer(&json!({
        "input_map": [{"i": word}], "output_map": [{word: "got.to", "ext.ml_inference.first": "got.i"}],
        "model_config": {"to": "dog"},
    }));
    let after = infer(&json!({
        "input_map": [{"i": "t", "to": "_request.ext.ml_inference.first"}], "output_map": [{"n": "got"}],
        "one_to_one": true,
    }));
    let both = json!({"request_processors": [before], "response_processors": [after]});
    app.done("PUT /_search/pipeline/both", both).await;
    let index = json!({
        "settings": {"default_pipeline": "says", "index.knn": true},
        "mappings": {"properties": {"v": {"type": "knn_vector", "dimension": 3}}},
    });
    app.done("PUT /notes", index).await;
    for (id, text) in [("a", "a cat"), ("b", "one more dog")] {
        let request = format!("PUT /notes/_doc/{id}?refresh=true");
        let (status, answer) = app.call(&request, Some(json!({"t": text}))).await;
        assert_eq!(status, 201, "{answer}");
    }
    app
}

fn sources(answer: &Value) -> Value {
    let hits = answer["hits"]["hits"].as_array();
    let hits = hits.unwrap_or_else(|| panic!("{answer}")).iter();
    hits.map(|hit| hit["_source"].clone()).collect()
}

#[rstest]
#[tokio::test]
async fn a_document_is_stored_with_what_the_model_says(#[future(awt)] notes: App) {
    let stored = notes.seen("/notes/_doc/a").await;
    let expected = json!({"t": "a cat", "said": "a cat", "v": [5.0, 0.5, -1.25]});
    assert_eq!(stored["_source"], expected);
}

#[rstest]
#[tokio::test]
async fn a_model_changes_a_search_and_its_hits(#[future(awt)] notes: App) {
    let search =
        json!({"query": {"match": {"t": "cat"}}, "_source": ["t"], "search_pipeline": "both"});
    let expected = json!([{"t": "one more dog", "n": {"i": "one more dog", "to": "cat"}}]);
    let answer = notes.done("POST /notes/_search", search.clone()).await;
    assert_eq!(sources(&answer), expected);
    let lines = format!("{{\"index\": \"notes\"}}\n{search}\n");
    let request = notes.server.post("/_msearch");
    let request = request.content_type("application/x-ndjson").text(lines);
    let several: Value = request.await.json();
    assert_eq!(sources(&several["responses"][0]), expected);
    let later = "POST /notes/_plugins/_asynchronous_search?wait_for_completion_timeout=20s";
    let later = notes.done(later, search).await;
    assert_eq!(sources(&later["response"]), expected);
}

/// The queries of such a search are only known after its pipeline, which may also say which model they ask.
#[rstest]
#[case::with_a_model(r#", "model_id": "m""#, json!([]))]
#[case::with_that_of_the_pipeline("", json!([{"neural_query_enricher": {"default_model_id": "m"}}]))]
#[tokio::test]
async fn a_model_can_write_a_query_that_asks_a_model(
    #[future(awt)] notes: App,
    #[case] model: &str,
    #[case] more: Value,
) {
    let template = format!(
        r#"{{"_source": ["t"], "query": {{"neural": {{"v": {{"query_text": "${{w}}", "k": 1{model}}}}}}}}}"#
    );
    let infer = infer(&json!({
        "input_map": [{"i": "query.match.t.query"}], "output_map": [{"w": "got.i"}], "query_template": template,
    }));
    let mut processors = vec![infer];
    processors.extend(more.as_array().expect("processors").clone());
    let search = |text: &str| {
        json!({
            "query": {"match": {"t": text}}, "search_pipeline": {"request_processors": processors},
        })
    };
    // The model embeds a text as its length.
    let short = notes.done("POST /notes/_search", search("12345")).await;
    assert_eq!(sources(&short), json!([{"t": "a cat"}]));
    let long = notes
        .done("POST /notes/_search", search("123456789012"))
        .await;
    assert_eq!(sources(&long), json!([{"t": "one more dog"}]));
}

#[rstest]
#[tokio::test]
async fn why_a_written_query_gets_no_answer_is_told(#[future(awt)] notes: App) {
    let neural =
        r#"{"query": {"neural": {"v": {"query_text": "${w}", "k": 1, "model_id": "gone"}}}}"#;
    let infer = infer(&json!({
        "input_map": [{"i": "query.match.t.query"}], "output_map": [{"w": "got.i"}], "query_template": neural,
    }));
    let search = json!({
        "query": {"match": {"t": "a"}}, "search_pipeline": {"request_processors": [infer]},
    });
    let (status, answer) = notes.call("POST /notes/_search", Some(search)).await;
    assert_eq!((status, reason(&answer)), (404, "Failed to find model"));
}

#[rstest]
#[case::before("request_processors", json!({"input_map": [{"i": "query"}], "output_map": [{"query": "x"}]}))]
#[case::after("response_processors", json!({}))]
#[tokio::test]
async fn a_search_whose_model_is_gone_is_refused(
    #[future(awt)] notes: App,
    #[case] processors: &str,
    #[case] options: Value,
) {
    let mut infer = infer(&options);
    infer["ml_inference"]["model_id"] = json!("gone");
    let search = json!({"query": {"match_all": {}}, "search_pipeline": {processors: [infer]}});
    let (status, answer) = notes.call("POST /notes/_search", Some(search)).await;
    assert_eq!((status, reason(&answer)), (404, "Failed to find model"));
}
